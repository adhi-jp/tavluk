use crate::language::{Locale, Text, text};
use crate::{
    folders::{Decision, Store},
    git::{self, Place, Report},
    images::{self, ImageInfo, Images},
    paths::{Context, Environment, LocalFiles, ResolveError},
    pty::{Sessions, bind_distribution, transport::Key},
    shell::{self, Profile},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    ffi::OsString,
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

#[derive(Serialize)]
pub struct Checked {
    #[serde(flatten)]
    place: Profile,
    #[serde(skip_serializing_if = "Option::is_none")]
    undecided: Option<Undecided>,
}

/// The folder that the user has to decide about before Git may run there.
#[derive(Debug, PartialEq, Serialize)]
pub struct Undecided {
    path: String,
    repository: bool,
}

#[derive(Deserialize)]
pub struct Choice {
    path: String,
    trusted: bool,
}

pub struct Projects {
    pub folders: Arc<Store>,
    files: OnceLock<LocalFiles>,
    windows: OnceLock<git::Service>,
    wsl: OnceLock<git::Service>,
    homes: Mutex<HashMap<String, Arc<Mutex<Option<String>>>>>,
    pub images: OnceLock<Images>,
}

impl Projects {
    pub fn new(folders: Store) -> Self {
        Self {
            folders: Arc::new(folders),
            files: OnceLock::new(),
            windows: OnceLock::new(),
            wsl: OnceLock::new(),
            homes: Mutex::default(),
            images: OnceLock::new(),
        }
    }

    pub(crate) fn files(&self) -> &LocalFiles {
        self.files
            .get_or_init(|| LocalFiles::with_list(shell::distributions))
    }

    fn files_for(&self, env: &Environment) -> LocalFiles {
        match env {
            // A Windows directory or a link in it must not start WSL.
            Environment::Windows => LocalFiles {
                local_drive: self.files().local_drive,
                ..LocalFiles::new(vec![])
            },
            Environment::Wsl(_) => self.files().clone(),
        }
    }

    fn git(&self, env: &Environment) -> &git::Service {
        let service = match env {
            Environment::Windows => &self.windows,
            Environment::Wsl(_) => &self.wsl,
        };
        service.get_or_init(|| git::Service::new(self.files_for(env), self.folders.clone()))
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
        self.status_in(&env, location)
    }

    pub fn repository_file(
        &self,
        sessions: &Sessions,
        location: Location,
        path: &str,
    ) -> Result<git::FileReport, String> {
        let current = || sessions.environment(location.epoch, location.key, true);
        let env = current()?;
        let dir = self.directory(&env, &location.directory)?;
        let report = self.git(&env).repository_file(
            &env,
            &dir,
            location.hostname.as_deref(),
            location.root.as_deref(),
            path,
            Instant::now() + git::LIMIT,
        );
        if current()? != env {
            return Ok(git::FileReport::Unavailable);
        }
        Ok(report)
    }

    pub fn commit(
        &self,
        sessions: &Sessions,
        location: Location,
        token: &str,
    ) -> git::CommitReport {
        if !git::valid_token(token) {
            return git::CommitReport::Invalid;
        }
        let current = || sessions.environment(location.epoch, location.key, true);
        let Ok(env) = current() else {
            return git::CommitReport::Unavailable;
        };
        let Ok(dir) = self.directory(&env, &location.directory) else {
            return git::CommitReport::Unsupported;
        };
        let report = self.git(&env).commit(
            &env,
            &dir,
            location.hostname.as_deref(),
            location.root.as_deref(),
            token,
            Instant::now() + git::LIMIT,
        );
        if current().as_ref() != Ok(&env) {
            return git::CommitReport::Unavailable;
        }
        report
    }

    fn status_in(&self, env: &Environment, location: Location) -> Result<Report, String> {
        let dir = self.directory(env, &location.directory)?;
        let git = self.git(env);
        let deadline = Instant::now() + git::LIMIT;
        let root = match location.root {
            // Once the page knows the root, a refresh needs only one invocation.
            Some(root) => self.directory(env, &root)?,
            None => match git.locate(env, &dir, deadline) {
                Ok(Place {
                    root: Some(root), ..
                }) => root,
                Ok(_) => return Ok(git::no_repository()),
                Err(report) => return Ok(report),
            },
        };
        Ok(git.status(env, &root, deadline))
    }

    /// Checks the place of a new tab, and whether the user has decided about its repository.
    pub fn check(&self, mut place: Profile, reported: bool) -> Result<Checked, String> {
        bind_distribution(&mut place, shell::default_distribution);
        let env = place.environment();
        if reported {
            let env = env.as_ref().ok_or(Text::NeedWslDistribution.get())?;
            place.directory = place.inherited_directory(&self.files_for(env), &place.directory)?;
        }
        // Without the name of the distribution, neither a decision nor Git is possible.
        let undecided = if let Some(env) = env {
            let found = self.locate_start(&env, &mut place, Profile::validate, |dir| {
                let deadline = Instant::now() + Duration::from_secs(5);
                self.git(&env).locate(&env, dir, deadline).ok()
            })?;
            self.undecided(&env, found)
        } else {
            place.directory = place.validate()?;
            None
        };
        Ok(Checked { place, undecided })
    }

    fn locate_start(
        &self,
        env: &Environment,
        profile: &mut Profile,
        validate: impl FnOnce(&Profile) -> Result<String, String>,
        mut locate: impl FnMut(&str) -> Option<Place>,
    ) -> Result<Place, String> {
        // WSL root discovery already ran cd and pwd -P. Reuse that check only
        // for the exact directory, keeping the original spelling for launch.
        let path = profile.directory.as_str();
        let (directory, found) = if matches!(env, Environment::Wsl(_))
            && (path == "~" || path.starts_with('/'))
            && let Ok(directory) = self.directory(env, path)
            && (path == "~" || path == directory)
        {
            let mut found = locate(&directory);
            if found.as_ref().is_none_or(|p| p.directory != directory) {
                profile.directory = validate(profile)?;
                // A typed path can activate a mount that discovery skipped.
                if found.is_none() {
                    found = locate(&directory);
                }
            }
            (directory, found)
        } else {
            profile.directory = validate(profile)?;
            let directory = self
                .directory(env, &profile.directory)
                .unwrap_or_else(|_| profile.directory.clone());
            let found = locate(&directory);
            (directory, found)
        };
        Ok(found.unwrap_or(Place {
            directory,
            root: None,
        }))
    }

    fn undecided(&self, env: &Environment, place: Place) -> Option<Undecided> {
        let repository = place.root.is_some();
        let path = place.root.unwrap_or(place.directory);
        self.folders
            .decision(env, &path)
            .is_none()
            .then_some(Undecided { path, repository })
    }

    pub fn remember(&self, place: Profile, choice: Option<Choice>) -> Result<(), String> {
        let decision = match choice {
            Some(Choice { path, trusted }) => Some(Decision {
                environment: place.environment().ok_or(Text::NeedWslDistribution.get())?,
                path,
                trusted,
            }),
            None => None,
        };
        self.folders.remember(place, decision)
    }

    pub fn trust(
        &self,
        sessions: &Sessions,
        location: Location,
        root: String,
        trusted: bool,
    ) -> Result<(), String> {
        self.folders.decide(Decision {
            environment: sessions.environment(location.epoch, location.key, true)?,
            path: root,
            trusted,
        })
    }

    pub fn recent(
        &self,
        sessions: &Sessions,
        location: Location,
    ) -> Result<images::Recent, String> {
        let env = sessions.environment(location.epoch, location.key, false)?;
        self.recent_in(&env, location)
    }

    fn recent_in(&self, env: &Environment, location: Location) -> Result<images::Recent, String> {
        let start = Instant::now();
        let dir = self.directory(env, &location.directory)?;
        let root = self.root(env, &dir, location.root);
        let files = self.files_for(env);
        images::recent_since(&files, env, root.as_deref().unwrap_or(&dir), start)
            .map_err(|_| Text::CannotList.get().into())
    }

    pub fn explore(&self, sessions: &Sessions, location: Location) -> Result<(), String> {
        let env = sessions.environment(location.epoch, location.key, false)?;
        crate::open::explorer(&self.folder(&env, &location.directory)?)
    }

    fn folder(&self, env: &Environment, directory: &str) -> Result<PathBuf, String> {
        let files = self.files_for(env);
        let path = self.windows_directory(&files, env, directory)?;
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
                .locate(env, dir, Instant::now() + Duration::from_secs(2))
                .ok()?
                .root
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

    pub(crate) fn link_target(
        &self,
        sessions: &Sessions,
        location: Location,
        kind: &str,
        candidates: Vec<String>,
    ) -> Result<OsString, String> {
        let epoch = location.epoch;
        let key = location.key;
        let repository = !matches!(kind, "web" | "image");
        let current = || sessions.environment(epoch, key, repository);
        let env = current()?;
        let target = match (kind, candidates.as_slice()) {
            ("web", [url]) => crate::open::web_url(url)
                .ok_or(Text::WebLink.get())?
                .as_str()
                .into(),
            ("commit", [token]) => {
                let dir = self.directory(&env, &location.directory)?;
                self.git(&env)
                    .commit_id(
                        &env,
                        &dir,
                        location.hostname.as_deref(),
                        location.root.as_deref(),
                        token,
                        Instant::now() + git::LIMIT,
                    )
                    .map_err(|_| Text::LinkRepository.get())?
                    .into()
            }
            ("image", _) => {
                let path = self.resolve(&env, location, candidates)?;
                images::external_path(self.files(), &path)
                    .map_err(|e| text::image_open_failed(Locale::current(), e))?
                    .into_os_string()
            }
            ("html" | "markdown" | "text", [name]) => {
                let dir = self.directory(&env, &location.directory)?;
                self.git(&env)
                    .repository_path(
                        &env,
                        &dir,
                        location.hostname.as_deref(),
                        location.root.as_deref(),
                        name,
                        Instant::now() + git::LIMIT,
                    )
                    .map_err(|_| Text::LinkRepository.get())?
                    .into_os_string()
            }
            _ => return Err(Text::OpenRetry.get().into()),
        };
        if current()? != env {
            return Err(Text::OpenRetry.get().into());
        }
        Ok(target)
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
mod test_data {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/strings.rs"
    ));
}

#[cfg(test)]
static STRINGS: test_data::Strings = test_data::Strings::new(include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/unit-preview.json"
)));

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::windows::process::CommandExt,
        path::Path,
        process::{Command, Stdio},
    };
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    fn empty() -> Projects {
        Projects::new(Store::load(Path::new("target")))
    }

    fn projects() -> Projects {
        let service = empty();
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
        use std::os::windows::fs::symlink_dir;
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
        let network = empty();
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
                eprintln!(
                    include_str!(concat!(
                        env!("CARGO_MANIFEST_DIR"),
                        "/tests/fixtures/strings/skipped_symbolic_links.txt"
                    )),
                    error = e
                );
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
                STRINGS.get("wsl_working_directory"),
            )
            .unwrap();
        assert_eq!(
            path.to_str().unwrap(),
            STRINGS.get("windows_wsl_working_directory")
        );
    }

    fn place(shell: &str, directory: &str) -> Profile {
        Profile {
            shell: shell.into(),
            directory: directory.into(),
        }
    }

    fn question(path: &str, repository: bool) -> Option<Undecided> {
        Some(Undecided {
            path: path.into(),
            repository,
        })
    }

    #[test]
    fn validation_can_make_a_wsl_repository_visible() {
        let projects = projects();
        let mut profile = place("wsl:D", "/mount/repo/sub");
        let mounted = std::cell::Cell::new(false);
        let found = projects
            .locate_start(
                &Environment::Wsl("D".into()),
                &mut profile,
                |p| {
                    mounted.set(true);
                    Ok(p.directory.clone())
                },
                |dir| {
                    mounted.get().then(|| Place {
                        directory: dir.into(),
                        root: Some("/mount/repo".into()),
                    })
                },
            )
            .unwrap();
        assert_eq!(found.root.as_deref(), Some("/mount/repo"));
    }

    #[test]
    fn an_exact_wsl_location_already_checked_the_start_directory() {
        let projects = projects();
        let env = Environment::Wsl("D".into());
        projects
            .homes
            .lock()
            .unwrap()
            .insert("D".into(), Arc::new(Mutex::new(Some("/home/test".into()))));
        for (path, expected) in [("~", "/home/test"), ("/a b", "/a b")] {
            let mut profile = place("wsl:D", path);
            let locate = |dir: &str| {
                assert_eq!(dir, expected);
                Some(Place {
                    directory: dir.into(),
                    root: None,
                })
            };
            let found = projects
                .locate_start(&env, &mut profile, |_| panic!(), locate)
                .unwrap();
            assert_eq!(found.directory, expected);
            assert_eq!(profile.directory, path);
        }
        let reject = |_: &Profile| Err(String::new());
        for path in ["file:///a", "/a\nb", "/link/../a", "//host", "~/a"] {
            let mut profile = place("wsl:D", path);
            assert!(
                projects
                    .locate_start(&env, &mut profile, reject, |_| panic!())
                    .is_err()
            );
        }
        let target = Place {
            directory: "/real".into(),
            root: None,
        };
        for mut result in [None, Some(target)] {
            let mut profile = place("wsl:D", "/link");
            assert!(
                projects
                    .locate_start(&env, &mut profile, reject, |_| result.take())
                    .is_err()
            );
        }
    }

    #[test]
    fn each_place_is_asked_about_until_the_user_decides() {
        // Outside of the checkout, which can itself be a repository.
        let tmp = tempfile::tempdir().unwrap();
        // A question names the folder as the disk spells it. TEMP can hold a short name.
        let real = |path: &Path| {
            let real = path.canonicalize().unwrap();
            PathBuf::from(real.to_str().unwrap().trim_start_matches(r"\\?\"))
        };
        let root = real(tmp.path());
        let path = |name: &str| root.join(name).to_str().unwrap().to_owned();
        for name in [r"repo\.git", r"repo\a", r"repo\b", r"plain\child", "beside"] {
            fs::create_dir_all(path(name)).unwrap();
        }
        fs::write(path(r"repo\.git\HEAD"), []).unwrap();
        let projects = Projects::new(Store::load(tmp.path()));
        let check = |directory: &str| {
            let checked = projects
                .check(place("powershell", directory), false)
                .unwrap();
            assert_eq!(checked.place.shell, "powershell");
            assert_eq!(checked.place.directory, directory);
            checked.undecided
        };
        let decide = |directory: &str, path: &str, trusted| {
            let choice = Choice {
                path: path.into(),
                trusted,
            };
            projects
                .remember(place("powershell", directory), Some(choice))
                .unwrap();
        };
        let (repo, plain) = (path("repo"), path("plain"));
        for name in ["repo", r"repo\a", r"repo\b"] {
            assert_eq!(check(&path(name)), question(&repo, true));
        }
        // The spelling of TEMP leads to the same question and the same decision.
        let spelled = tmp.path().join(r"repo\b");
        let spelled = spelled.to_str().unwrap();
        assert_eq!(check(spelled), question(&repo, true));
        // A typed path with the verbatim prefix means the folder without it.
        let typed = place("powershell", &format!(r"\\?\{}", path(r"repo\a")));
        let checked = projects.check(typed, false).unwrap();
        assert_eq!(checked.place.directory, path(r"repo\a"));
        assert_eq!(checked.undecided, question(&repo, true));
        decide(&path(r"repo\a"), &repo, true);
        for name in ["repo", r"repo\a", r"repo\b"] {
            assert_eq!(check(&path(name)), None);
        }
        assert_eq!(check(spelled), None);
        assert_eq!(check(&plain), question(&plain, false));
        decide(&plain, &plain, false);
        assert_eq!(check(&plain), None);
        for name in [r"plain\child", "beside"] {
            assert_eq!(check(&path(name)), question(&path(name), false));
        }
        let recent: Vec<_> = projects
            .folders
            .recent()
            .into_iter()
            .map(|p| p.directory)
            .collect();
        assert_eq!(recent, [plain, path(r"repo\a")]);

        let checked = projects.check(place("powershell", "~"), false).unwrap();
        assert_eq!(checked.place.directory, "~");
        let home = real(&std::env::home_dir().unwrap());
        assert!(home.starts_with(checked.undecided.unwrap().path));
        assert_eq!(
            serde_json::to_value(projects.check(place("powershell", &repo), true).unwrap())
                .unwrap(),
            serde_json::json!({"shell": "powershell", "directory": repo})
        );
    }

    #[test]
    fn a_reported_folder_must_be_local_and_a_typed_one_is_asked_about_itself() {
        let tmp = tempfile::tempdir_in("target").unwrap();
        let sub = std::env::current_dir()
            .unwrap()
            .join(tmp.path())
            .join("sub");
        fs::create_dir_all(sub.join(".git")).unwrap();
        fs::write(sub.join(".git/HEAD"), []).unwrap();
        fs::create_dir(sub.join("a")).unwrap();
        let sub = sub.join("a").to_str().unwrap().to_owned();
        let refused = Text::ReportedFolderRefused.get();
        let missing = Text::ShellFolderMissing.get();
        let error = |projects: &Projects, directory: &str| {
            projects
                .check(place("powershell", directory), true)
                .err()
                .unwrap()
        };
        let local = projects();
        for share in [r"\\server.invalid\share", r"\\wsl.localhost\D\home", "~"] {
            assert_eq!(error(&local, share), refused);
        }
        assert_eq!(error(&local, &format!(r"{sub}\missing")), missing);

        let network = empty();
        network.files.get_or_init(|| LocalFiles {
            local_drive: |_| false,
            ..LocalFiles::new(vec![])
        });
        assert_eq!(error(&network, &sub), refused);
        assert_eq!(error(&network, &format!(r"{sub}\missing")), refused);
        let typed = network.check(place("powershell", &sub), false).unwrap();
        assert_eq!(
            serde_json::to_value(typed).unwrap(),
            serde_json::json!({
                "shell": "powershell",
                "directory": sub,
                "undecided": {"path": sub, "repository": false},
            })
        );
    }

    // CI has no WSL and skips this test by the first words of its name.
    #[test]
    fn wsl_checks_a_real_directory_before_launch_and_asks_about_its_repository() {
        let wsl = |args: &[&str]| {
            let output = Command::new("wsl.exe")
                .creation_flags(CREATE_NO_WINDOW.0)
                .stdin(Stdio::null())
                .arg("--exec")
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        struct Folder(String);
        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = Command::new("wsl.exe")
                    .creation_flags(CREATE_NO_WINDOW.0)
                    .args(["--exec", "find", "-P", &self.0, "-depth", "-delete"])
                    .status();
            }
        }
        let folder = Folder(wsl(&["mktemp", "-d", "/tmp/tavluk.XXXXXXXXXX"]));
        let base = &folder.0;
        let repo = format!(
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/unit-preview/unicode_checkout_path.txt"
            )),
            base = base
        );
        wsl(&["mkdir", "-p", &format!("{repo}/.git"), &format!("{repo}/a")]);
        wsl(&["touch", &format!("{repo}/.git/HEAD")]);
        wsl(&[
            "ln",
            "-s",
            STRINGS.get("unicode_link_target"),
            &format!("{base}/link"),
        ]);
        let shell = format!("wsl:{}", wsl(&["printenv", "WSL_DISTRO_NAME"]));
        let data = tempfile::tempdir_in("target").unwrap();
        let projects = Projects::new(Store::load(data.path()));
        let link = format!("{base}/link");
        for reported in [false, true] {
            let start = Instant::now();
            let checked = projects.check(place("wsl", &link), reported).unwrap();
            println!(
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/fixtures/unit-preview/elapsed_check.txt"
                )),
                elapsed = start.elapsed()
            );
            assert_eq!(checked.place.shell, shell);
            assert_eq!(checked.place.directory, link);
            assert_eq!(checked.undecided, question(&repo, true));
        }
        let choice = Choice {
            path: repo.clone(),
            trusted: false,
        };
        projects
            .remember(place(&shell, &link), Some(choice))
            .unwrap();
        let checked = projects.check(place(&shell, &repo), true).unwrap();
        assert_eq!(checked.undecided, None);
        let home = projects.check(place("wsl", "~"), false).unwrap();
        assert_eq!(home.place.directory, "~");
        assert!(home.undecided.unwrap().path.starts_with('/'));
        let missing = place(&shell, &format!("{base}/missing"));
        assert!(projects.check(missing, true).is_err());
        let share = projects.check(place(&shell, "//server.invalid/share"), true);
        assert_eq!(share.err().unwrap(), Text::ReportedFolderRefused.get());
    }

    #[test]
    fn images_are_found_without_git_and_the_state_needs_trust() {
        const REPOSITORY: &str = "TAVLUK_TEST_REPOSITORY";
        let Some(repo) = std::env::var_os(REPOSITORY).map(PathBuf::from) else {
            let tmp = tempfile::tempdir_in("target").unwrap();
            let base = std::env::current_dir().unwrap().join(tmp.path());
            let repo = base.join(STRINGS.get("local_checkout_name"));
            fs::create_dir_all(repo.join("sub")).unwrap();
            fs::write(repo.join(STRINGS.get("local_image_name")), []).unwrap();
            let run = |command: &mut Command| {
                let output = command
                    .creation_flags(CREATE_NO_WINDOW.0)
                    .stdin(Stdio::null())
                    .output()
                    .unwrap();
                assert!(output.status.success(), "{output:?}");
                String::from_utf8_lossy(&output.stdout).into_owned()
            };
            run(Command::new("git.exe").arg("init").arg(&repo));
            // Every Git that this second process starts writes to the trace file.
            let output = run(Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "--nocapture"])
                .arg("preview::tests::images_are_found_without_git_and_the_state_needs_trust")
                .env("GIT_TRACE", base.join("trace"))
                .env(REPOSITORY, repo));
            assert!(output.contains("1 passed"), "{output}");
            return;
        };
        let trace = PathBuf::from(std::env::var_os("GIT_TRACE").unwrap());
        let projects = Projects::new(Store::load(repo.parent().unwrap()));
        let env = Environment::Windows;
        let root = repo.to_str().unwrap().to_owned();
        let image = repo.join(STRINGS.get("local_image_name"));
        let location = |directory: &str, root: Option<&String>| Location {
            epoch: 1,
            key: Key {
                id: 1,
                generation: 1,
            },
            directory: repo.join(directory).to_str().unwrap().into(),
            root: root.cloned(),
            hostname: None,
        };
        let state = |root| projects.status_in(&env, location("sub", root)).unwrap();
        for decision in [None, Some(false), Some(true)] {
            if let Some(trusted) = decision {
                let decision = Decision {
                    environment: env.clone(),
                    path: root.clone(),
                    trusted,
                };
                projects.folders.decide(decision).unwrap();
            }
            // A known root serves even if the working folder has disappeared.
            for (directory, known) in [("sub", None), ("sub", Some(&root)), ("gone", Some(&root))] {
                let recent = projects
                    .recent_in(&env, location(directory, known))
                    .unwrap();
                assert_eq!(recent.images.len(), 1);
                assert_eq!(recent.images[0].path, image);
                let candidates = vec![STRINGS.get("local_image_name").into()];
                let found = projects.resolve(&env, location(directory, known), candidates);
                assert_eq!(found.unwrap(), image);
            }
            if decision != Some(true) {
                for known in [None, Some(&root)] {
                    assert_eq!(state(known), Report::Untrusted { root: root.clone() });
                }
            }
            assert!(!trace.exists());
        }
        for known in [None, Some(&root)] {
            assert!(matches!(state(known), Report::Repository(s) if s.root == root));
        }
        assert!(fs::read_to_string(trace).unwrap().contains("status"));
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
        fs::write(sub.join(STRINGS.get("short_image_name")), []).unwrap();
        fs::write(base.join(STRINGS.get("matching_image_name")), []).unwrap();
        assert_eq!(
            lookup(&[
                STRINGS.get("unmatched_image_name"),
                STRINGS.get("matching_image_name"),
                STRINGS.get("short_image_name")
            ])
            .unwrap(),
            base.join(STRINGS.get("matching_image_name"))
        );
        fs::write(sub.join("file.txt"), []).unwrap();
        assert_eq!(
            lookup(&["file.txt", STRINGS.get("short_image_name")]).unwrap_err(),
            Text::SupportedImage.get()
        );
        let message = lookup(&["missing.png", "other.png"]).unwrap_err();
        assert!(!message.contains("missing") && !message.contains("other"));
    }
}
