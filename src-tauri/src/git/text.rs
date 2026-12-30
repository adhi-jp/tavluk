use super::{CommitReport as Error, Environment, Service, local::Local, run, wsl};
use serde::Serialize;
use std::{fs::File, io::Read, path::PathBuf, time::Instant};

const MAX_TEXT: u64 = 1024 * 1024;

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FileReport {
    File { root: String, text: String },
    Untrusted,
    Unavailable,
    TooLarge,
    Unsupported,
}

fn relative(name: &str) -> bool {
    name.len() <= 16384
        && name.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && !part.eq_ignore_ascii_case(".git")
                && !part.ends_with(['.', ' '])
                && !part.contains([':', '\\', '~'])
                && !part.chars().any(char::is_control)
        })
}

struct WorktreeFile {
    root: String,
    path: PathBuf,
    file: File,
    len: u64,
    _held: Option<File>,
}

impl Service {
    /// Check the working copy, including files Git ignores. The page may veto
    /// the discovered root, but cannot supply a different one.
    fn worktree_file(
        &self,
        env: &Environment,
        dir: &str,
        hostname: Option<&str>,
        known_root: Option<&str>,
        name: &str,
        deadline: Instant,
    ) -> Result<WorktreeFile, FileReport> {
        if !relative(name) {
            return Err(FileReport::Unavailable);
        }
        let (local, root, _held) =
            match Local::worktree(self, env, dir, hostname, known_root, deadline) {
                Ok(worktree) => worktree,
                Err(Error::Untrusted) => return Err(FileReport::Untrusted),
                Err(_) => return Err(FileReport::Unavailable),
            };
        let full = format!("{}/{name}", root.trim_end_matches(['/', '\\']));
        let parent = if name.contains('/') {
            full.rsplit_once('/').unwrap().0
        } else {
            &root
        };
        let Ok(path) = local.path(&full) else {
            return Err(FileReport::Unavailable);
        };
        // Check the whole path without following links before looking for a
        // nested repository. Its trust decision is independent of this one.
        if self.files.open(&path, false, false).is_err()
            || self
                .locate(env, parent, deadline)
                .ok()
                .and_then(|p| p.root)
                .as_ref()
                != Some(&root)
        {
            return Err(FileReport::Unavailable);
        }
        if let Environment::Wsl(distro) = env {
            // Opening a Linux FIFO for reading can block before metadata is available.
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return Err(FileReport::Unavailable);
            };
            let mut check = wsl(distro, "/", left);
            check.args(["/usr/bin/test", "-f", &full]);
            if !run(&mut check, deadline).is_ok_and(|out| !out.timed_out && out.status.success()) {
                return Err(FileReport::Unavailable);
            }
        }
        if self.folders.decision(env, &root) != Some(true) {
            return Err(FileReport::Untrusted);
        }
        let Ok((file, path)) = self.files.checked_open(&path, true, false) else {
            return Err(FileReport::Unavailable);
        };
        let Ok(meta) = file.metadata() else {
            return Err(FileReport::Unavailable);
        };
        if !meta.is_file() {
            return Err(FileReport::Unavailable);
        }
        Ok(WorktreeFile {
            root,
            path,
            file,
            len: meta.len(),
            _held,
        })
    }

    pub fn repository_path(
        &self,
        env: &Environment,
        dir: &str,
        hostname: Option<&str>,
        known_root: Option<&str>,
        name: &str,
        deadline: Instant,
    ) -> Result<PathBuf, FileReport> {
        let file = self.worktree_file(env, dir, hostname, known_root, name, deadline)?;
        if self.folders.decision(env, &file.root) != Some(true) {
            return Err(FileReport::Untrusted);
        }
        Ok(file.path)
    }

    pub fn repository_file(
        &self,
        env: &Environment,
        dir: &str,
        hostname: Option<&str>,
        known_root: Option<&str>,
        name: &str,
        deadline: Instant,
    ) -> FileReport {
        let WorktreeFile {
            root,
            file,
            len,
            _held,
            ..
        } = match self.worktree_file(env, dir, hostname, known_root, name, deadline) {
            Ok(file) => file,
            Err(report) => return report,
        };
        if len > MAX_TEXT {
            return FileReport::TooLarge;
        }
        let mut bytes = Vec::new();
        if file.take(MAX_TEXT + 1).read_to_end(&mut bytes).is_err() {
            return FileReport::Unavailable;
        }
        if bytes.len() as u64 > MAX_TEXT {
            return FileReport::TooLarge;
        }
        if self.folders.decision(env, &root) != Some(true) {
            return FileReport::Untrusted;
        }
        match String::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => FileReport::File { root, text },
            _ => FileReport::Unsupported,
        }
    }
}
