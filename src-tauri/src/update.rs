use crate::language::{Locale, Text, text};
use crate::{
    Desktop, files,
    holders::{image, users},
    window,
};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashSet},
    fs::{self, File},
    io::{self, Read},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{self, Command},
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{RemoteRelease, Update, Updater, UpdaterExt};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM},
        Storage::FileSystem::FILE_SHARE_READ,
        System::Registry::*,
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, HSTRING},
};

#[derive(Serialize, Deserialize)]
pub struct Stage {
    pub release: Value,
    pub tried: bool,
    // Only other versions. The restart button can still reset tried for this one.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    previous_attempts: BTreeSet<String>,
}

fn version(release: &Value) -> Option<Version> {
    serde_json::from_value::<RemoteRelease>(release.clone())
        .ok()
        .map(|r| r.version)
}

impl Stage {
    fn read_with_version(dir: &Path) -> Option<(Self, Version)> {
        let data = fs::read(dir.join("state.json")).ok()?;
        let stage: Self = serde_json::from_slice(&data).ok()?;
        let version = version(&stage.release)?;
        Some((stage, version))
    }

    pub fn read(dir: &Path) -> Option<Self> {
        Self::read_with_version(dir).map(|(stage, _)| stage)
    }

    fn attempts(previous: Option<(Self, Version)>) -> BTreeSet<String> {
        let Some((mut stage, version)) = previous else {
            return BTreeSet::new();
        };
        if stage.tried {
            stage.previous_attempts.insert(version.to_string());
        }
        stage.previous_attempts
    }

    pub fn pending(dir: &Path, current: &Version, complete: bool) -> Option<Self> {
        let (release, previous_attempts) = match Self::read_with_version(dir) {
            Some((mut stage, v)) if eligible(current, &v, complete) => {
                if complete && stage.previous_attempts.insert(current.to_string()) {
                    let _ = stage.save(dir);
                }
                return Some(stage);
            }
            Some((stage, v)) if v == *current => {
                if stage.tried {
                    return None;
                }
                (stage.release, stage.previous_attempts)
            }
            // Remember a manual installation even if the user later goes back.
            previous if complete => {
                fs::create_dir_all(dir).ok()?;
                let mut attempts = Self::attempts(previous);
                attempts.remove(&current.to_string());
                (
                    json!({"version": current.to_string(), "platforms": {}}),
                    attempts,
                )
            }
            _ => return None,
        };
        let _ = Self {
            release,
            tried: true,
            previous_attempts,
        }
        .save(dir);
        None
    }

    fn save(&self, dir: &Path) -> io::Result<()> {
        files::replace(&dir.join("state.json"), &serde_json::to_vec(self)?)
    }

    pub fn replace(dir: &Path, release: &Value, bytes: Option<&[u8]>) -> io::Result<Self> {
        let previous = Self::read_with_version(dir);
        if let Some(bytes) = bytes {
            fs::create_dir_all(dir)?;
            files::replace(&dir.join("setup.exe"), bytes)?;
        }
        // A withdrawn release can bring an earlier version back into the feed.
        let mut previous_attempts = match previous {
            Some((old, _)) if old.release == *release => return Ok(old),
            previous => Self::attempts(previous),
        };
        let tried = version(release).is_some_and(|v| previous_attempts.remove(&v.to_string()));
        let stage = Self {
            tried,
            release: release.clone(),
            previous_attempts,
        };
        stage.save(dir)?;
        Ok(stage)
    }

    fn attempt(
        &mut self,
        dir: &Path,
        _verified: File,
        launch: impl FnOnce(&mut Command) -> io::Result<()>,
    ) -> io::Result<()> {
        // Hold the verified file through CreateProcess so it cannot be replaced.
        self.tried = true;
        self.save(dir)?;
        launch(Command::new(dir.join("setup.exe")).args(["/P", "/UPDATE", "/R"]))
    }
}

pub fn verified(dir: &Path, update: &Update) -> Option<File> {
    let mut file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(dir.join("setup.exe"))
        .ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    update.verify(&bytes).ok()?;
    Some(file)
}

fn registry(key: &str, name: &str) -> Option<String> {
    let mut value = vec![0u16; 32768];
    let mut size = (value.len() * 2) as u32;
    // RegGetValueW takes a byte count even for a UTF-16 string.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(value.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    String::from_utf16(&value[..size as usize / 2])
        .ok()
        .map(|s| s.trim_end_matches('\0').to_owned())
}

fn same_path(a: &Path, b: &Path) -> bool {
    let normalize = |path: &Path| {
        path.to_str()
            .map(|s| s.strip_prefix(r"\\?\").unwrap_or(s).to_lowercase())
    };
    normalize(a).is_some_and(|a| normalize(b).as_ref() == Some(&a))
}

pub fn install_folder(key: &str, running: &Path) -> Option<PathBuf> {
    let command = registry(key, "UninstallString")?;
    let path = command.strip_prefix('"')?.strip_suffix('"')?;
    let folder = Path::new(path).parent()?;
    same_path(folder, running).then(|| folder.to_owned())
}

fn collect_files(dir: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect_files(&entry.path(), files)?;
        } else if kind.is_file() {
            files.push(entry.path());
        }
    }
    Ok(())
}

pub fn running_installer(setup: &Path) -> Option<u32> {
    users(&[setup.to_owned()]).ok()?.iter().find_map(|info| {
        let pid = info.Process.dwProcessId;
        same_path(&image(pid)?, setup).then_some(pid)
    })
}

fn foreground(pid: u32) {
    unsafe extern "system" fn show(window: HWND, installer: LPARAM) -> BOOL {
        let mut owner = 0;
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut owner));
            if owner != installer.0 as u32 || !IsWindowVisible(window).as_bool() {
                return BOOL(1);
            }
            let popup = GetWindow(window, GW_ENABLEDPOPUP).unwrap_or(window);
            if IsIconic(popup).as_bool() {
                let _ = ShowWindowAsync(popup, SW_RESTORE);
            }
            BOOL::from(!SetForegroundWindow(popup).as_bool())
        }
    }
    unsafe {
        let _ = EnumWindows(Some(show), LPARAM(pid as isize));
    }
}

pub fn in_use(dir: &Path) -> io::Result<Vec<String>> {
    let mut files = Vec::new();
    collect_files(dir, &mut files)?;
    let mut names = Vec::new();
    for info in users(&files)? {
        let pid = info.Process.dwProcessId;
        let name = image(pid)
            .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
            .unwrap_or_else(|| {
                let name = String::from_utf16_lossy(&info.strAppName);
                let name = name.trim_end_matches('\0');
                if name.is_empty() {
                    text::update_process_id(Locale::current(), pid)
                } else {
                    name.to_owned()
                }
            });
        names.push(name);
    }
    names.sort();
    names.dedup();
    Ok(names)
}

/// A restart begins before the previous Tavluk and its consoles have quite ended.
pub fn blockers(dir: &Path) -> io::Result<Vec<String>> {
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        // A second instance holds tavluk.exe until the single-instance window answers.
        unsafe {
            let _ = PeekMessageW(
                &mut MSG::default(),
                None,
                0,
                0,
                PM_NOREMOVE | PM_QS_SENDMESSAGE,
            );
        }
        let names = in_use(dir)?;
        if names.is_empty() || Instant::now() > end {
            return Ok(names);
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Problem {
    PreviousFailure,
    CheckFailed,
    InUse(Vec<String>),
}

#[derive(Debug, PartialEq)]
enum Action<F> {
    Open,
    Exit(u32),
    Problem(Problem),
    Install(F),
}

fn decide<F>(
    auto: bool,
    tried: bool,
    installer: impl FnOnce() -> Option<u32>,
    verify: impl FnOnce() -> Option<F>,
    blockers: impl FnOnce() -> io::Result<Vec<String>>,
) -> Action<F> {
    if let Some(pid) = installer() {
        return Action::Exit(pid);
    }
    if !auto {
        return Action::Open;
    }
    let Some(file) = verify() else {
        return Action::Open;
    };
    if tried {
        return Action::Problem(Problem::PreviousFailure);
    }
    match blockers() {
        Ok(names) if names.is_empty() => Action::Install(file),
        Ok(names) => Action::Problem(Problem::InUse(names)),
        Err(_) => Action::Problem(Problem::CheckFailed),
    }
}

fn eligible(current: &Version, release: &Version, complete: bool) -> bool {
    release > current || (!complete && release == current)
}

pub(crate) fn configured(config: &tauri::Config) -> bool {
    config
        .plugins
        .0
        .get("updater")
        .and_then(|json| serde_json::from_value::<tauri_plugin_updater::Config>(json.clone()).ok())
        .is_some_and(|c| {
            !c.pubkey.trim().is_empty()
                && c.require_signed_version
                && !c.endpoints.is_empty()
                && c.endpoints.iter().all(|url| url.scheme() == "https")
        })
}

fn updater(app: &AppHandle, complete: bool) -> Option<Updater> {
    app.updater_builder()
        .version_comparator(move |current, release| eligible(&current, &release.version, complete))
        .configure_client(|client| {
            client
                .https_only(true)
                .connect_timeout(Duration::from_secs(15))
                .read_timeout(Duration::from_secs(60))
                .timeout(Duration::from_secs(30 * 60))
        })
        .build()
        .ok()
}

fn notes(text: Option<&str>) -> String {
    text.unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\r' | '\n'))
        .take(500)
        .collect()
}

fn threshold(current: &Version, release: &Value) -> Option<Version> {
    let below = Version::parse(release.get("important_below")?.as_str()?).ok()?;
    (current < &below).then_some(below)
}

#[derive(Clone, Serialize, PartialEq)]
pub(crate) struct Card {
    version: String,
    notes: String,
    important: bool,
    problem: Option<Problem>,
    #[serde(skip)]
    threshold: Option<Version>,
}

impl Card {
    fn new(current: &Version, update: &Update, problem: Option<Problem>) -> Self {
        let threshold = threshold(current, &update.raw_json);
        Self {
            version: update.version.clone(),
            notes: notes(update.body.as_deref()),
            important: threshold.is_some(),
            problem,
            threshold,
        }
    }

    fn problem(previous: Option<&Card>, version: &str, tried: bool) -> Option<Problem> {
        if tried {
            return Some(Problem::PreviousFailure);
        }
        previous
            .filter(|card| card.version == version)
            .and_then(|card| card.problem.clone())
    }
}

pub(crate) struct Service {
    key: String,
    install: PathBuf,
    dir: PathBuf,
    stage: Mutex<()>,
    card: Mutex<Option<Card>>,
    schedule: Schedule,
}

#[derive(Default)]
struct Schedule {
    requested: Mutex<bool>,
    changed: Condvar,
}

impl Schedule {
    fn resume(&self) {
        *self.requested.lock().unwrap() = true;
        self.changed.notify_one();
    }

    fn wait(&self, delay: Duration) -> bool {
        // A setting change can arrive while the previous check is finishing.
        let (mut requested, timeout) = self
            .changed
            .wait_timeout_while(self.requested.lock().unwrap(), delay, |requested| {
                !*requested
            })
            .unwrap();
        *requested = false;
        !timeout.timed_out()
    }
}

impl Service {
    pub(crate) fn resume_checks(&self) {
        self.schedule.resume();
    }

    pub(crate) fn start(app: &AppHandle, auto: bool) -> Option<Self> {
        let key = format!(
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{}",
            app.package_info().name
        );
        let install = install_folder(&key, &app.path().resource_dir().ok()?)?;
        let mut service = Self {
            key,
            install,
            dir: app.path().app_local_data_dir().ok()?.join("update"),
            stage: Mutex::default(),
            card: Mutex::default(),
            schedule: Schedule::default(),
        };
        service.card = Mutex::new(service.apply(app, auto));
        Some(service)
    }

    fn complete(&self, app: &AppHandle) -> bool {
        registry(&self.key, "DisplayVersion").as_deref()
            == Some(&app.package_info().version.to_string())
    }

    fn restore(app: &AppHandle, stage: &Stage, complete: bool) -> Option<Update> {
        let update = updater(app, complete)?
            .restore_update(stage.release.clone())
            .ok()??;
        (update.download_url.scheme() == "https").then_some(update)
    }

    fn apply(&self, app: &AppHandle, auto: bool) -> Option<Card> {
        let current = &app.package_info().version;
        let complete = self.complete(app);
        let mut stage = Stage::pending(&self.dir, current, complete)?;
        let mut update = None;
        let action = decide(
            auto,
            stage.tried,
            || running_installer(&self.dir.join("setup.exe")),
            || {
                update = Self::restore(app, &stage, complete);
                verified(&self.dir, update.as_ref()?)
            },
            || blockers(&self.install),
        );
        let problem = match action {
            Action::Open => return None,
            Action::Exit(pid) => {
                foreground(pid);
                exit(app);
            }
            Action::Problem(reason) => reason,
            Action::Install(file) => {
                if stage
                    .attempt(&self.dir, file, |cmd| cmd.spawn().map(drop))
                    .is_ok()
                {
                    exit(app);
                }
                Problem::PreviousFailure
            }
        };
        Some(Card::new(current, &update?, Some(problem)))
    }

    pub(crate) fn card(&self) -> Option<Card> {
        self.card.lock().ok()?.clone()
    }
}

fn exit(app: &AppHandle) -> ! {
    app.cleanup_before_exit();
    process::exit(0)
}

fn enabled(data: &Desktop) -> bool {
    data.settings.lock().is_ok_and(|s| s.auto_update())
}

impl Service {
    fn check(&self, app: &AppHandle, data: &Desktop) -> Option<()> {
        if !enabled(data) {
            return None;
        }
        install_folder(&self.key, &self.install)?;
        let updater = updater(app, self.complete(app))?;
        let Some(update) = tauri::async_runtime::block_on(updater.check()).ok()? else {
            return Some(());
        };
        if update.download_url.scheme() != "https" {
            return None;
        }
        let mut lock = self.stage.lock().ok()?;
        let file = verified(&self.dir, &update);
        let bytes = if file.is_none() {
            drop(lock);
            if !enabled(data) {
                return None;
            }
            let bytes = tauri::async_runtime::block_on(update.download(|_, _| {}, || {})).ok()?;
            lock = self.stage.lock().ok()?;
            Some(bytes)
        } else {
            None
        };
        if !enabled(data) {
            return None;
        }
        let stage = Stage::replace(&self.dir, &update.raw_json, bytes.as_deref()).ok()?;
        drop(lock);

        let mut card = self.card.lock().ok()?;
        let problem = Card::problem(card.as_ref(), &update.version, stage.tried);
        let next = Card::new(&app.package_info().version, &update, problem);
        if card.as_ref() != Some(&next) {
            *card = Some(next.clone());
            drop(card);
            let _ = app.emit("update", next);
        }
        Some(())
    }

    fn notify(&self, app: &AppHandle, data: &Desktop, seen: &mut HashSet<Version>) {
        let Some(card) = self.card() else { return };
        if !first_notice(seen, card.threshold) {
            return;
        }
        let sessions = app.state::<Arc<crate::pty::Sessions>>();
        let transport = &sessions.transport;
        let Some(ticket) = transport.notice_ticket() else {
            return;
        };
        let may_publish = || transport.can_publish_notice(ticket);
        let Ok(Some((Some(false), (Some(mut toasts), watcher)))) =
            crate::publisher_after_focus(Some(&data.toasts), &data.settings, may_publish, || {
                crate::window_focused(app)
            })
        else {
            return;
        };
        if watcher.current().auto_update && watcher.current().enabled {
            let app = app.clone();
            let locale = Locale::current();
            let _ = toasts.show(
                0,
                &[
                    text::important_update(locale, &card.version),
                    Text::RestartToApply.in_locale(locale).into(),
                ],
                None,
                move |_| window::show(&app),
                || {},
                may_publish,
            );
        }
    }

    fn restart(&self, app: &AppHandle, data: &Desktop) -> Result<(), String> {
        let lock = self
            .stage
            .lock()
            .map_err(|_| Text::SaveUpdateFailed.get())?;
        let mut stage = Stage::read(&self.dir).ok_or(Text::UpdateDamaged.get())?;
        let update =
            Self::restore(app, &stage, self.complete(app)).ok_or(Text::UpdateDamaged.get())?;
        let _file = verified(&self.dir, &update).ok_or(Text::UpdateDamaged.get())?;
        if !enabled(data) || install_folder(&self.key, &self.install).is_none() {
            return Err(Text::UpdateDisabled.get().into());
        }
        stage.tried = false;
        stage
            .save(&self.dir)
            .map_err(|_| Text::SaveUpdateFailed.get())?;
        // No replacement between consent and exit. The exit handler never takes this lock.
        std::mem::forget(lock);
        app.request_restart();
        Ok(())
    }
}

fn first_notice(seen: &mut HashSet<Version>, threshold: Option<Version>) -> bool {
    threshold.is_some_and(|v| seen.insert(v))
}

pub(crate) fn check_loop(app: &AppHandle) {
    let data = app.state::<Arc<Desktop>>().inner().clone();
    if data.update.is_none() {
        return;
    }
    let app = app.clone();
    let _ = thread::Builder::new().spawn(move || {
        let Some(service) = &data.update else { return };
        let mut seen = HashSet::new();
        service.notify(&app, &data, &mut seen);
        loop {
            let success = service.check(&app, &data).is_some();
            service.notify(&app, &data, &mut seen);
            service.schedule.wait(Duration::from_secs(if success {
                6 * 3600
            } else {
                30 * 60
            }));
        }
    });
}

pub(crate) fn restart(app: &AppHandle, data: &Desktop) -> Result<(), String> {
    data.update
        .as_ref()
        .ok_or(Text::UpdateDamaged.get())?
        .restart(app, data)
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
    "/tests/fixtures/unit-update.json"
)));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resuming_during_a_check_wakes_the_worker_once() {
        let schedule = Schedule::default();
        schedule.resume();
        schedule.resume();
        assert!(schedule.wait(Duration::from_secs(1)));
        assert!(!schedule.wait(Duration::ZERO));
    }

    #[test]
    fn checking_needs_a_public_key_https_endpoints_and_signed_versions() {
        let active = |key: &str, endpoints: &[&str], signed: bool| {
            let mut config = tauri::Config::default();
            config.plugins.0.insert(
                "updater".into(),
                json!({"pubkey": key, "endpoints": endpoints, "requireSignedVersion": signed}),
            );
            configured(&config)
        };
        let address = ["https://example.invalid/latest.json"];
        assert!(!active("", &address, true));
        assert!(!active("public", &[], true));
        assert!(!active(
            "public",
            &["http://example.invalid/latest.json"],
            true
        ));
        assert!(!active("public", &address, false));
        assert!(active("public", &address, true));
    }

    #[test]
    fn the_shipped_configuration_can_find_updates() {
        let text = include_str!("../tauri.conf.json");
        assert!(configured(&serde_json::from_str(text).unwrap()));
    }

    #[test]
    fn only_complete_installations_are_recorded() {
        let tmp = tempfile::tempdir_in("target").unwrap();
        let dir = tmp.path();
        let current = Version::new(2, 0, 0);
        assert!(Stage::pending(dir, &current, false).is_none());
        assert!(Stage::read(dir).is_none());
        let release = json!({"version":"2.0.0", "notes":"installed", "platforms":{}});
        Stage::replace(dir, &release, Some(b"test")).unwrap();
        assert!(
            !Stage::pending(dir, &Version::new(1, 0, 0), true)
                .unwrap()
                .tried
        );
        assert!(!Stage::read(dir).unwrap().tried);
        assert!(Stage::pending(dir, &Version::new(3, 0, 0), false).is_none());
        assert!(!Stage::read(dir).unwrap().tried);
        assert!(Stage::pending(dir, &current, true).is_none());
        let saved = Stage::read(dir).unwrap();
        assert!(saved.tried);
        assert_eq!(saved.release["notes"], "installed");
        assert!(Stage::pending(dir, &current, true).is_none());
    }

    #[test]
    fn upgrades_and_repairs_yield_to_the_running_installer_before_verification() {
        let tmp = tempfile::tempdir_in("target").unwrap();
        let dir = tmp.path();
        let release = json!({"version":"2.0.0", "platforms":{}});
        Stage {
            release,
            tried: true,
            previous_attempts: BTreeSet::new(),
        }
        .save(dir)
        .unwrap();
        for (major, complete) in [(1, true), (1, false), (2, false)] {
            let current = Version::new(major, 0, 0);
            let stage = Stage::pending(dir, &current, complete).unwrap();
            assert_eq!(
                decide::<()>(
                    true,
                    stage.tried,
                    || Some(42),
                    || panic!("{}", STRINGS.get("unexpected_verification")),
                    || panic!("{}", STRINGS.get("unexpected_file_check"))
                ),
                Action::Exit(42)
            );
            assert_eq!(
                decide(
                    true,
                    stage.tried,
                    || None,
                    || Some(()),
                    || panic!("{}", STRINGS.get("unexpected_file_check"))
                ),
                Action::Problem(Problem::PreviousFailure)
            );
        }
    }

    #[test]
    fn a_manual_installer_has_priority_even_before_an_automatic_attempt() {
        for auto in [true, false] {
            assert_eq!(
                decide::<()>(
                    auto,
                    false,
                    || Some(42),
                    || panic!("{}", STRINGS.get("unexpected_verification")),
                    || panic!("{}", STRINGS.get("unexpected_file_check"))
                ),
                Action::Exit(42)
            );
        }
        for tried in [true, false] {
            assert_eq!(
                decide::<()>(
                    false,
                    tried,
                    || None,
                    || panic!("{}", STRINGS.get("unexpected_verification")),
                    || panic!("{}", STRINGS.get("unexpected_file_check"))
                ),
                Action::Open
            );
        }
    }

    #[test]
    fn only_a_verified_update_with_no_files_in_use_is_installed() {
        let installer = || None;
        assert_eq!(
            decide::<()>(
                true,
                false,
                installer,
                || None,
                || panic!("{}", STRINGS.get("unexpected_file_check"))
            ),
            Action::Open
        );
        let verify = || Some(());
        let unavailable = || Err(io::Error::other("unavailable"));
        assert_eq!(
            decide(true, false, installer, verify, unavailable),
            Action::Problem(Problem::CheckFailed)
        );
        assert_eq!(
            decide(true, false, installer, verify, || Ok(vec![
                "a.exe".into(),
                "b.exe".into()
            ])),
            Action::Problem(Problem::InUse(vec!["a.exe".into(), "b.exe".into()]))
        );
        assert_eq!(
            decide(true, false, installer, verify, || Ok(vec![])),
            Action::Install(())
        );
    }

    #[test]
    fn a_failed_write_prevents_launch_and_a_failed_launch_counts_as_an_attempt() {
        let tmp = tempfile::tempdir_in("target").unwrap();
        let dir = tmp.path();
        let setup = dir.join("setup.exe");
        fs::write(&setup, b"test").unwrap();
        let mut stage = Stage {
            release: json!({"version": "2.0.0", "url": "https://example.invalid/setup.exe", "signature": "test"}),
            tried: false,
            previous_attempts: BTreeSet::new(),
        };
        let missing = dir.join("missing");
        assert!(
            stage
                .attempt(&missing, File::open(&setup).unwrap(), |_| panic!(
                    "{}",
                    STRINGS.get("unexpected_launch_without_record")
                ))
                .is_err()
        );
        stage.tried = false;
        let result = stage.attempt(dir, File::open(&setup).unwrap(), |cmd| {
            assert!(Stage::read(dir).unwrap().tried);
            assert_eq!(cmd.get_program(), setup.as_os_str());
            assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["/P", "/UPDATE", "/R"]);
            Err(io::Error::other(STRINGS.get("injected_launch_failure")))
        });
        assert!(result.is_err());
        assert!(Stage::read(dir).unwrap().tried);
    }

    #[test]
    fn the_card_keeps_a_failed_attempt_even_after_another_download() {
        let problem = Card::problem(None, "2.0.0", true);
        assert_eq!(problem, Some(Problem::PreviousFailure));
        let card = Card {
            version: "2.0.0".into(),
            notes: String::new(),
            important: false,
            problem,
            threshold: None,
        };
        assert_eq!(
            Card::problem(Some(&card), "2.0.0", false),
            Some(Problem::PreviousFailure)
        );
        assert_eq!(Card::problem(Some(&card), "3.0.0", false), None);
    }

    #[test]
    fn the_page_gets_only_the_version_notes_importance_and_problem() {
        for (problem, expected) in [
            (None, Value::Null),
            (Some(Problem::PreviousFailure), json!("previousFailure")),
            (Some(Problem::CheckFailed), json!("checkFailed")),
            (
                Some(Problem::InUse(vec!["a.exe".into(), "b.exe".into()])),
                json!({"inUse":["a.exe","b.exe"]}),
            ),
        ] {
            let card = Card {
                version: "1.5.0".into(),
                notes: String::new(),
                important: true,
                problem,
                threshold: Some(Version::new(1, 4, 0)),
            };
            assert_eq!(
                serde_json::to_value(card).unwrap(),
                json!({"version":"1.5.0","notes":"","important":true,"problem":expected})
            );
        }
    }

    #[test]
    fn the_same_version_is_eligible_only_for_repair() {
        let current = Version::new(1, 2, 0);
        for complete in [false, true] {
            assert!(!eligible(&current, &Version::new(1, 1, 9), complete));
            assert!(eligible(&current, &Version::new(1, 3, 0), complete));
        }
        assert!(eligible(&current, &Version::new(1, 2, 0), false));
        assert!(!eligible(&current, &Version::new(1, 2, 0), true));
    }

    #[test]
    fn importance_depends_on_the_running_version_and_the_threshold() {
        let current = Version::new(1, 9, 0);
        for release in [
            json!({}),
            json!({"important_below": "bad"}),
            json!({"important_below": "1.8.9"}),
            json!({"important_below": "1.9.0"}),
        ] {
            assert_eq!(threshold(&current, &release), None);
        }
        let release = json!({"version": "1.11.0", "important_below": "1.10.0"});
        assert_eq!(threshold(&current, &release), Some(Version::new(1, 10, 0)));
    }

    #[test]
    fn each_threshold_only_notifies_once_even_if_it_returns() {
        let mut seen = HashSet::new();
        assert!(!first_notice(&mut seen, None));
        assert!(first_notice(&mut seen, Some(Version::new(1, 2, 0))));
        assert!(!first_notice(&mut seen, Some(Version::new(1, 2, 0))));
        assert!(first_notice(&mut seen, Some(Version::new(1, 3, 0))));
        assert!(!first_notice(&mut seen, Some(Version::new(1, 2, 0))));
    }

    #[test]
    fn notes_keep_line_breaks_and_count_characters_after_filtering() {
        assert_eq!(notes(None), "");
        assert_eq!(
            notes(Some(STRINGS.get("release_notes_with_controls"))),
            STRINGS.get("cleaned_release_notes")
        );
        assert_eq!(
            notes(Some(&format!(
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/fixtures/unit-update/release_notes_with_prefix_and_suffix.txt"
                )),
                STRINGS.get("repeated_release_note_character").repeat(500)
            ))),
            STRINGS.get("repeated_release_note_character").repeat(500)
        );
    }
}
