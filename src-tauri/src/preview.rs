use crate::language::{Locale, Text, text};
use crate::{
    git::{self, Report},
    images::{self, ImageInfo, Images},
    paths::{Context, Environment, LocalFiles, ResolveError},
    pty::{Sessions, transport::Key},
    shell,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter};

#[derive(Deserialize)]
pub struct Location {
    pub epoch: u32,
    key: Key,
    directory: String,
    hostname: Option<String>,
    root: Option<String>,
}

#[derive(Serialize)]
pub struct Preview {
    path: PathBuf,
    info: ImageInfo,
}

#[derive(Default)]
pub struct Projects {
    files: OnceLock<LocalFiles>,
    windows: OnceLock<git::Service>,
    wsl: OnceLock<git::Service>,
    homes: Mutex<HashMap<String, Arc<Mutex<Option<String>>>>>,
    pub images: OnceLock<Images>,
}

impl Projects {
    pub(crate) fn files(&self) -> &LocalFiles {
        self.files
            .get_or_init(|| LocalFiles::with_list(shell::distributions))
    }

    fn git(&self, env: &Environment) -> &git::Service {
        match env {
            // A Windows directory or a junction in it must not start WSL.
            Environment::Windows => self
                .windows
                .get_or_init(|| git::Service::new(LocalFiles::new(vec![]))),
            Environment::Wsl(_) => self
                .wsl
                .get_or_init(|| git::Service::new(self.files().clone())),
        }
    }

    fn home(&self, env: &Environment) -> Result<String, String> {
        let error = Text::ImageHomeUnknown.get();
        let Environment::Wsl(name) = env else {
            return std::env::home_dir()
                .and_then(|p| p.into_os_string().into_string().ok())
                .ok_or_else(|| error.into());
        };
        let files = self.files();
        if !files.installed(name) {
            return Err(Text::LocalFolder.get().into());
        }
        let home = self
            .homes
            .lock()
            .unwrap()
            .entry(name.clone())
            .or_default()
            .clone();
        let mut home = home.lock().unwrap();
        if let Some(path) = home.as_ref() {
            return Ok(path.clone());
        }
        let limit = Duration::from_secs(5);
        let mut command = git::wsl(name, "/", limit);
        command.args(["printenv", "HOME"]);
        let result = git::run(&mut command, Instant::now() + limit).map_err(|_| error)?;
        let path = String::from_utf8(result.stdout).map_err(|_| error)?;
        let path = path.trim_end_matches(['\r', '\n']);
        if result.timed_out
            || result.incomplete
            || !result.status.success()
            || !files.wsl_directory(name, path)
        {
            return Err(error.into());
        }
        *home = Some(path.into());
        Ok(path.into())
    }

    fn directory(&self, env: &Environment, path: &str) -> Result<String, String> {
        let path = if path == "~" {
            self.home(env)?
        } else {
            path.to_owned()
        };
        let context = Context {
            environment: env,
            directory: &path,
            hostname: None,
            home: None,
            root: None,
        };
        let dir = context
            .directory_path()
            .map_err(|_| Text::LocalFolder.get())?;
        if let Environment::Wsl(name) = env
            && !self.files().wsl_directory(name, &dir)
        {
            return Err(Text::LocalFolder.get().into());
        }
        Ok(dir)
    }

    pub fn status(&self, sessions: &Sessions, location: Location) -> Result<Report, String> {
        let env = sessions.environment(location.epoch, location.key, true)?;
        let dir = self.directory(&env, &location.directory)?;
        let git = self.git(&env);
        if let Some(root) = location.root {
            Ok(git.refresh(&env, &self.directory(&env, &root)?))
        } else {
            Ok(git.query(&env, &dir))
        }
    }

    pub fn recent(
        &self,
        sessions: &Sessions,
        location: Location,
    ) -> Result<images::Recent, String> {
        let start = Instant::now();
        let env = sessions.environment(location.epoch, location.key, false)?;
        let dir = self.directory(&env, &location.directory)?;
        let root = self.root(&env, &dir, location.root);
        let files = match env {
            Environment::Windows => &LocalFiles::new(vec![]),
            Environment::Wsl(_) => self.files(),
        };
        images::recent_since(files, &env, root.as_deref().unwrap_or(&dir), start)
            .map_err(|_| Text::CannotList.get().into())
    }

    pub fn explore(&self, sessions: &Sessions, location: Location) -> Result<(), String> {
        let env = sessions.environment(location.epoch, location.key, false)?;
        crate::open::explorer(&self.folder(&env, &location.directory)?)
    }

    fn folder(&self, env: &Environment, directory: &str) -> Result<PathBuf, String> {
        let files = match env {
            // A Windows directory or a link in it must not start WSL.
            Environment::Windows => &LocalFiles {
                local_drive: self.files().local_drive,
                ..LocalFiles::new(vec![])
            },
            Environment::Wsl(_) => self.files(),
        };
        let path = self.windows_directory(files, env, directory)?;
        match files.checked_open(&path, false, true) {
            Ok((file, path)) if file.metadata().is_ok_and(|m| m.is_dir()) => {
                // With a trailing separator, the name cannot stand for a program beside the folder.
                Ok(path.join(""))
            }
            Ok(_) => Err(Text::FolderMissing.get().into()),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                Err(Text::FolderMissing.get().into())
            }
            Err(_) => Err(Text::FolderRefused.get().into()),
        }
    }

    fn windows_directory(
        &self,
        files: &LocalFiles,
        env: &Environment,
        directory: &str,
    ) -> Result<PathBuf, String> {
        let refused = || Text::FolderRefused.get().to_owned();
        let directory = self.directory(env, directory).map_err(|_| refused())?;
        let context = Context {
            environment: env,
            directory: &directory,
            hostname: None,
            home: None,
            root: None,
        };
        context
            .windows_path(&directory, &directory)
            .and_then(|path| files.normalize(&path))
            .map_err(|_| refused())
    }

    fn root(&self, env: &Environment, dir: &str, known: Option<String>) -> Option<String> {
        let root = known.or_else(|| {
            self.git(env)
                .discover(env, dir, Instant::now() + Duration::from_secs(2))
                .ok()
        })?;
        self.directory(env, &root).ok()
    }

    fn resolve(
        &self,
        env: &Environment,
        location: Location,
        candidates: Vec<String>,
    ) -> Result<PathBuf, String> {
        if candidates.is_empty()
            || candidates.len() > 64
            || candidates
                .iter()
                .any(|s| s.len() > 32767 || s.chars().any(char::is_control))
        {
            return Err(Text::LocalFolder.get().into());
        }
        let files = self.files();
        let mut base = None;
        let mut root = None;
        let mut home = None;
        let mut refused = false;
        // All candidates and parent traversals share one budget for WSL links.
        let deadline = Instant::now() + Duration::from_secs(5);
        for text in candidates {
            let mut context = Context {
                environment: env,
                hostname: location.hostname.as_deref(),
                directory: &location.directory,
                home: None,
                root: None,
            };
            // An absolute path works even if the original folder has since
            // disappeared. Resolve a shared Linux base only once per search.
            if context.relative(&text) {
                if base.is_none() {
                    let dir = self.directory(env, &location.directory)?;
                    base = Some(match env {
                        Environment::Windows => dir,
                        Environment::Wsl(name) => match files.relative_base(name, &dir, deadline) {
                            Ok(base) => base,
                            // A vanished working directory still allows a retry at the Git root.
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => dir,
                            Err(_) => {
                                return Err(Text::ImageFolderUnknown.get().into());
                            }
                        },
                    });
                    root = self.root(env, base.as_deref().unwrap(), location.root.clone());
                }
                context.directory = base.as_deref().unwrap();
                context.root = root.as_deref();
            }
            if context.home_relative(&text) && home.is_none() {
                home = Some(self.home(env)?);
            }
            context.home = home.as_deref();
            match files.resolve_before(&text, &context, deadline) {
                Ok(path) if images::image_name(&path) => return Ok(path),
                Ok(_) => return Err(Text::SupportedImage.get().into()),
                Err(ResolveError::Refused(_)) => refused = true,
                Err(ResolveError::NotFound(_)) => {}
            }
        }
        if refused {
            Err(Text::ImagePathRefused.get().into())
        } else {
            Err(Text::ImageNotFound.get().into())
        }
    }

    pub fn open(
        &self,
        app: AppHandle,
        sessions: &Sessions,
        location: Location,
        candidates: Vec<String>,
    ) -> Result<Preview, String> {
        let epoch = location.epoch;
        let env = sessions.environment(epoch, location.key, false)?;
        let path = self.resolve(&env, location, candidates)?;
        let images = self.images.get_or_init(|| {
            Images::new(self.files().clone(), move |change| {
                let _ = app.emit("image-change", change);
            })
        });
        let info = images
            .open(&path)
            .map_err(|e| text::image_open_failed(Locale::current(), e))?;
        // The renderer may have been replaced while decoding the image.
        if let Err(error) = sessions.transport.check(epoch) {
            images.close(&info.id);
            return Err(error);
        }
        Ok(Preview { path, info })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn projects() -> Projects {
        let service = Projects::default();
        service.files.get_or_init(|| LocalFiles {
            local_drive: |letter| letter == 'C',
            ..LocalFiles::new(vec!["D".into()])
        });
        service
    }

    #[test]
    fn a_shell_report_cannot_select_a_server_or_another_distribution() {
        let projects = projects();
        for path in [
            r"\\server\share",
            r"\\wsl.localhost\D\home",
            "//host/share",
            "file://host/path",
            "file://wsl.localhost/D/home",
            "file:////host/share",
        ] {
            assert!(projects.directory(&Environment::Windows, path).is_err());
            assert!(
                projects
                    .directory(&Environment::Wsl("D".into()), path)
                    .is_err()
            );
        }
        for path in ["/mnt/z", "/mnt//z/a", "/mnt/c/../z", "/a\nb"] {
            assert!(
                projects
                    .directory(&Environment::Wsl("D".into()), path)
                    .is_err()
            );
        }
        assert!(
            projects
                .directory(&Environment::Wsl("Other".into()), "/home")
                .is_err()
        );
    }

    #[test]
    fn explorer_gets_only_existing_local_folders_with_a_trailing_separator() {
        use std::{
            os::windows::{fs::symlink_dir, process::CommandExt},
            process::Command,
        };
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;
        let tmp = tempfile::tempdir_in("target").unwrap();
        let base = std::env::current_dir().unwrap().join(tmp.path());
        let run = base.join("run");
        fs::create_dir(&run).unwrap();
        fs::write(base.join("run.exe"), []).unwrap();
        let run = run.to_str().unwrap();
        let shown = format!(r"{run}\");
        let projects = projects();
        let folder = |env: &Environment, path: &str| {
            projects
                .folder(env, path)
                .map(|path| path.into_os_string().into_string().unwrap())
        };
        let windows = Environment::Windows;
        let wsl = Environment::Wsl("D".into());
        assert_eq!(folder(&windows, run).unwrap(), shown);
        assert_eq!(folder(&windows, "C:/").unwrap(), r"C:\");
        let mounted = format!("/mnt/c/{}", run[3..].replace('\\', "/"));
        assert_eq!(folder(&wsl, &mounted).unwrap(), shown);
        for path in [format!("{run}.exe"), format!(r"{run}\missing")] {
            assert_eq!(
                folder(&windows, &path).unwrap_err(),
                Text::FolderMissing.get()
            );
        }
        let refused = Text::FolderRefused.get();
        for path in [r"\\server.invalid\share", r"\\wsl.localhost\D\home"] {
            assert_eq!(folder(&windows, path).unwrap_err(), refused);
            assert_eq!(folder(&wsl, path).unwrap_err(), refused);
        }
        let network = Projects::default();
        network.files.get_or_init(|| LocalFiles {
            local_drive: |_| false,
            ..LocalFiles::new(vec!["D".into()])
        });
        assert_eq!(network.folder(&windows, run).unwrap_err(), refused);
        assert_eq!(network.folder(&wsl, &mounted).unwrap_err(), refused);
        let link = |name: &str| folder(&windows, base.join(name).to_str().unwrap());
        let command = |args: &[&str]| {
            let output = Command::new("cmd.exe")
                .creation_flags(CREATE_NO_WINDOW.0)
                .args(["/d", "/c"])
                .args(args)
                .current_dir(&base)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        };
        command(&["mklink", "/j", "local", run]);
        assert_eq!(link("local").unwrap(), shown);
        let volume = command(&["mountvol", "C:", "/L"]);
        command(&["mklink", "/j", "volume", &volume]);
        assert_eq!(link("volume").unwrap_err(), refused);
        for (name, target) in [
            ("server", r"\\server.invalid\share"),
            ("wsl", r"\\wsl.localhost\D\home"),
        ] {
            if let Err(e) = symlink_dir(target, base.join(name)) {
                assert_eq!(e.raw_os_error(), Some(1314), "{e}");
                eprintln!("Skipped directory symbolic links: {e}");
                return;
            }
            assert_eq!(link(name).unwrap_err(), refused);
        }
    }

    #[test]
    fn a_wsl_folder_becomes_its_share_in_windows() {
        let projects = projects();
        let path = projects
            .windows_directory(
                projects.files(),
                &Environment::Wsl("D".into()),
                "/home/猫 x/app",
            )
            .unwrap();
        assert_eq!(path.to_str().unwrap(), r"\\wsl.localhost\D\home\猫 x\app");
    }

    #[test]
    fn the_first_existing_candidate_wins_including_at_the_original_root() {
        let tmp = tempfile::tempdir_in("target").unwrap();
        let base = std::env::current_dir().unwrap().join(tmp.path());
        let sub = base.join("other");
        fs::create_dir(&sub).unwrap();
        let projects = projects();
        let lookup = |options: &[&str]| {
            let location = Location {
                epoch: 1,
                key: Key {
                    id: 1,
                    generation: 1,
                },
                directory: sub.to_str().unwrap().into(),
                root: Some(base.to_str().unwrap().into()),
                hostname: None,
            };
            projects.resolve(
                &Environment::Windows,
                location,
                options.iter().map(|s| s.to_string()).collect(),
            )
        };
        fs::write(sub.join("猫.png"), []).unwrap();
        fs::write(base.join("1 猫.png"), []).unwrap();
        assert_eq!(
            lookup(&["saved 1 猫.png", "1 猫.png", "猫.png"]).unwrap(),
            base.join("1 猫.png")
        );
        fs::write(sub.join("file.txt"), []).unwrap();
        assert_eq!(
            lookup(&["file.txt", "猫.png"]).unwrap_err(),
            Text::SupportedImage.get()
        );
        let message = lookup(&["missing.png", "other.png"]).unwrap_err();
        assert!(!message.contains("missing") && !message.contains("other"));
    }
}
