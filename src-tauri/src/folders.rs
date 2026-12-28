use crate::language::{Locale, LocalizedText, Text, text};
use crate::{files, paths::Environment, shell::Profile};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::Mutex,
};

const RECENT: usize = 100;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Decision {
    pub environment: Environment,
    pub path: String,
    pub trusted: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Folders {
    #[serde(default)]
    decisions: Vec<Decision>,
    #[serde(default)]
    recent: Vec<Profile>,
}

impl Folders {
    fn decide(&mut self, new: Decision) {
        self.decisions
            .retain(|old| old.path != new.path || !same(&old.environment, &new.environment));
        self.decisions.push(new);
    }
}

fn same(a: &Environment, b: &Environment) -> bool {
    match (a, b) {
        (Environment::Wsl(a), Environment::Wsl(b)) => a.eq_ignore_ascii_case(b),
        _ => a == b,
    }
}

/// The folders that the user trusts or refused, and the ones opened last.
pub struct Store {
    path: PathBuf,
    pub warning: Option<LocalizedText>,
    blocked: bool,
    folders: Mutex<Folders>,
}

impl Store {
    pub fn load(dir: &Path) -> Self {
        let mut store = Self {
            path: dir.join("folders.json"),
            warning: None,
            blocked: false,
            folders: Mutex::default(),
        };
        let result = match fs::read(&store.path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return store,
            Err(e) => Err(e.to_string()),
            Ok(data) => serde_json::from_slice(&data).map_err(|e| e.to_string()),
        };
        match result {
            Ok(folders) => store.folders = Mutex::new(folders),
            Err(e) => match files::preserve(&store.path, |_| &e) {
                Ok(w) => store.warning = Some(w),
                Err(w) => {
                    store.warning = Some(w);
                    store.blocked = true;
                }
            },
        }
        store
    }

    pub fn decision(&self, environment: &Environment, path: &str) -> Option<bool> {
        let folders = self.folders.lock().unwrap();
        folders
            .decisions
            .iter()
            .find(|d| d.path == path && same(&d.environment, environment))
            .map(|d| d.trusted)
    }

    pub fn decide(&self, decision: Decision) -> Result<(), String> {
        let mut folders = self.folders.lock().unwrap();
        folders.decide(decision);
        self.save(&folders)
    }

    pub fn recent(&self) -> Vec<Profile> {
        self.folders.lock().unwrap().recent.clone()
    }

    pub fn remember(&self, place: Profile, decision: Option<Decision>) -> Result<(), String> {
        let home = place.directory == "~";
        if home && decision.is_none() {
            return Ok(());
        }
        let mut folders = self.folders.lock().unwrap();
        if let Some(decision) = decision {
            folders.decide(decision);
        }
        if !home {
            let environment = |p: &Profile| p.environment().unwrap_or(Environment::Wsl("".into()));
            let new = environment(&place);
            // The list may join two Windows folders that differ only in case, a decision never.
            let equal = |old: &str| match new {
                Environment::Windows => old.to_lowercase() == place.directory.to_lowercase(),
                Environment::Wsl(_) => old == place.directory,
            };
            folders
                .recent
                .retain(|old| !(equal(&old.directory) && same(&environment(old), &new)));
            folders.recent.insert(0, place);
            folders.recent.truncate(RECENT);
        }
        self.save(&folders)
    }

    // A failed write leaves the new state in memory until Tavluk ends.
    fn save(&self, folders: &Folders) -> Result<(), String> {
        if self.blocked {
            return Err(Text::FoldersPreserveFailed.get().into());
        }
        let data = serde_json::to_vec_pretty(folders).map_err(|e| e.to_string())?;
        files::replace(&self.path, &data)
            .map_err(|e| text::folders_save_failed(Locale::current(), e))
    }
}
