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

const INVALID: &str = "ローカルのフォルダーを指定してください。";
const UNSUPPORTED: &str = "このファイルは開けません。PNG、JPEG、WebP、GIF を指定してください。";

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
        let error = "ホームフォルダーを確認できません。絶対パスを指定してください。";
        let Environment::Wsl(name) = env else {
            return std::env::home_dir()
                .and_then(|p| p.into_os_string().into_string().ok())
                .ok_or_else(|| error.into());
        };
        let files = self.files();
        if !files.installed(name) {
            return Err(INVALID.into());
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
        let dir = context.directory_path().map_err(|_| INVALID)?;
        if let Environment::Wsl(name) = env
            && !self.files().wsl_directory(name, &dir)
        {
            return Err(INVALID.into());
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
            .map_err(|_| "一覧を取得できません。パスを入力してください。".into())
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
            return Err(INVALID.into());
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
                                return Err(
                                    "フォルダーを確認できません。絶対パスを指定してください。"
                                        .into(),
                                );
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
                Ok(_) => return Err(UNSUPPORTED.into()),
                Err(ResolveError::Refused(_)) => refused = true,
                Err(ResolveError::NotFound(_)) => {}
            }
        }
        if refused {
            Err("開けないパスです。ローカルの画像を指定してください。".into())
        } else {
            Err("画像が見つかりません。絶対パスを指定してください。".into())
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
            .map_err(|e| format!("画像を開けません。形式とサイズを確認してください。({e})"))?;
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
        assert_eq!(lookup(&["file.txt", "猫.png"]).unwrap_err(), UNSUPPORTED);
        let message = lookup(&["missing.png", "other.png"]).unwrap_err();
        assert!(!message.contains("missing") && !message.contains("other"));
    }
}
