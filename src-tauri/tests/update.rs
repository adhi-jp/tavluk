#[path = "fixtures/strings.rs"]
mod test_data;

static STRINGS: test_data::Strings = test_data::Strings::new(include_str!("fixtures/update.json"));

use base64::{Engine, engine::general_purpose::STANDARD};
use semver::Version;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tauri::test::{mock_builder, mock_context, noop_assets};
use tauri_plugin_updater::{Updater, UpdaterExt};
use tavluk_lib::update::{Stage, blockers, in_use, install_folder, running_installer, verified};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Storage::FileSystem::FILE_SHARE_READ,
        System::Registry::*,
        UI::WindowsAndMessaging::*,
    },
    core::{HSTRING, h, w},
};

// Public test vector for the four bytes "test" from tauri-plugin-updater's offline tests.
const PUBLIC: &str = "untrusted comment: minisign public key: A49EF4746FA6E6D7\nRWTX5qZvdPSepDGWg2bz8n6ArQnBMwgQK1geVosorcbLzcunD+KJ+cYe";
const SIGNATURE: &str = "untrusted comment: signature from tauri secret key\nRUTX5qZvdPSepPF2zsjvP/L/TQtBLRnWRvaq+4omK1UEugtQp/USrGiI1v762sDy3id3aor7bRC9ETyeot6lMHHrWoZ5hjUM1Qc=\ntrusted comment: timestamp:1791649051\tfile:payload\tversion:2.0.0\nDDq2CLOEl5cQmC2eJRHlnZPVViOZsu1CjpPKQoei4A/XBfkDqGO0B+QMrcrHgEQ5qV3mne75tdFWhJpqUXh9AA==";

fn updater() -> Updater {
    let mut context = mock_context(noop_assets());
    context.package_info_mut().version = Version::new(1, 0, 0);
    context.config_mut().plugins.0.insert(
        "updater".into(),
        json!({
            "pubkey": STANDARD.encode(PUBLIC),
            "endpoints": ["https://example.invalid/latest.json"],
            "requireSignedVersion": true,
        }),
    );
    let app = mock_builder()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .build(context)
        .unwrap();
    app.updater_builder()
        .configure_client(|_| panic!("{}", STRINGS.get("unexpected_network_request")))
        .build()
        .unwrap()
}

fn release() -> Value {
    json!({
        "version": "2.0.0",
        "important_below": "1.2.0",
        "platforms": {
            "windows-x86_64": {
                "url": "https://example.invalid/setup.exe",
                "signature": STANDARD.encode(SIGNATURE),
            }
        }
    })
}

#[test]
fn the_staged_file_must_match_the_signature_and_the_announced_version() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let dir = tmp.path().join("update");
    let updater = updater();
    let mut manifest = release();
    Stage::replace(&dir, &manifest, Some(b"test")).unwrap();
    let state = Stage::read(&dir).unwrap();
    assert!(!state.tried);
    assert_eq!(state.release, release());
    let update = updater.restore_update(state.release).unwrap().unwrap();
    let file = verified(&dir, &update).unwrap();
    let setup = dir.join("setup.exe");
    assert!(File::create(&setup).is_err());
    assert!(fs::rename(&setup, dir.join("old.exe")).is_err());
    drop(file);

    manifest["version"] = json!("3.0.0");
    let wrong = updater.restore_update(manifest).unwrap().unwrap();
    assert!(verified(&dir, &wrong).is_none());
    fs::write(&setup, b"Test").unwrap();
    assert!(verified(&dir, &update).is_none());
    Stage::replace(&dir, &release(), Some(b"test")).unwrap();
    assert!(verified(&dir, &update).is_some());
}

#[test]
fn recording_a_rollback_preserves_the_later_installed_release() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let dir = tmp.path();
    let current = Version::new(2, 0, 0);
    assert!(Stage::pending(dir, &current, true).is_none());
    let older = Version::new(1, 0, 0);
    assert!(Stage::pending(dir, &older, true).unwrap().tried);
    Stage::replace(dir, &release(), Some(b"test")).unwrap();
    assert!(Stage::pending(dir, &older, true).unwrap().tried);
}

#[test]
fn going_back_after_a_manual_installation_keeps_the_attempt_on_the_next_check() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let dir = tmp.path().join("update");
    let current = Version::new(2, 0, 0);
    assert!(Stage::pending(&dir, &current, true).is_none());
    assert!(!dir.join("setup.exe").exists());
    let state: Value = serde_json::from_slice(&fs::read(dir.join("state.json")).unwrap()).unwrap();
    assert_eq!(
        state,
        json!({"release":{"version":"2.0.0","platforms":{}}, "tried":true})
    );

    let older = Version::new(1, 0, 0);
    assert!(Stage::pending(&dir, &older, true).unwrap().tried);
    Stage::replace(&dir, &release(), Some(b"test")).unwrap();
    let pending = Stage::pending(&dir, &older, true).unwrap();
    assert!(pending.tried);
    assert_eq!(pending.release, release());
}

#[test]
fn a_complete_installation_replaces_only_older_state_and_leaves_the_installer_alone() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let dir = tmp.path();
    let state = dir.join("state.json");
    let mut expected = json!({"release": release(), "tried": false});
    fs::write(&state, expected.to_string()).unwrap();
    fs::write(dir.join("setup.exe"), b"test").unwrap();
    let pending = Stage::pending(dir, &Version::new(1, 0, 0), true).unwrap();
    assert!(!pending.tried);
    expected["previous_attempts"] = json!(["1.0.0"]);
    let saved: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    assert_eq!(saved, expected);
    assert!(Stage::pending(dir, &Version::new(3, 0, 0), true).is_none());
    let saved = Stage::read(dir).unwrap();
    assert_eq!(saved.release, json!({"version":"3.0.0","platforms":{}}));
    assert!(saved.tried);
    assert_eq!(fs::read(dir.join("setup.exe")).unwrap(), b"test");
}

#[test]
fn replacement_keeps_the_attempt_only_for_the_same_version() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let dir = tmp.path();
    let state = dir.join("state.json");
    let mut manifest = release();
    Stage::replace(dir, &manifest, Some(b"first")).unwrap();
    fs::write(
        &state,
        json!({"release": release(), "tried": true}).to_string(),
    )
    .unwrap();
    manifest["notes"] = json!(STRINGS.get("updated_release_notes"));
    Stage::replace(dir, &manifest, None).unwrap();
    assert_eq!(fs::read(dir.join("setup.exe")).unwrap(), b"first");
    let saved = Stage::read(dir).unwrap();
    assert!(saved.tried);
    assert_eq!(saved.release["notes"], STRINGS.get("updated_release_notes"));
    Stage::replace(dir, &manifest, Some(b"repaired")).unwrap();
    assert!(Stage::read(dir).unwrap().tried);
    manifest["version"] = json!("3.0.0");
    Stage::replace(dir, &manifest, Some(b"other")).unwrap();
    assert_eq!(fs::read(dir.join("setup.exe")).unwrap(), b"other");
    let saved = Stage::read(dir).unwrap();
    assert_eq!(saved.release["version"], "3.0.0");
    assert!(!saved.tried);
}

#[test]
fn a_withdrawn_release_does_not_reset_an_earlier_attempt() {
    for tried in [false, true] {
        let tmp = tempfile::tempdir_in("target").unwrap();
        let dir = tmp.path();
        fs::write(
            dir.join("state.json"),
            json!({"release": release(), "tried": tried}).to_string(),
        )
        .unwrap();
        let mut newer = release();
        newer["version"] = json!("3.0.0");
        assert!(!Stage::replace(dir, &newer, Some(b"newer")).unwrap().tried);
        Stage::replace(dir, &release(), Some(b"back")).unwrap();
        let pending = Stage::pending(dir, &Version::new(1, 0, 0), true).unwrap();
        assert_eq!(pending.tried, tried);
        assert_eq!(fs::read(dir.join("setup.exe")).unwrap(), b"back");
    }
}

#[test]
fn a_manual_installation_is_recorded_even_while_a_newer_update_waits() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let dir = tmp.path();
    let mut newer = release();
    newer["version"] = json!("3.0.0");
    Stage::replace(dir, &newer, Some(b"newer")).unwrap();
    let waiting = Stage::pending(dir, &Version::new(2, 0, 0), true).unwrap();
    assert_eq!(waiting.release, newer);
    assert!(!waiting.tried);
    assert!(
        Stage::replace(dir, &release(), Some(b"back"))
            .unwrap()
            .tried
    );
}

#[test]
fn a_manual_upgrade_remembers_both_installed_versions_after_a_rollback() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let dir = tmp.path();
    for major in [2, 3] {
        assert!(Stage::pending(dir, &Version::new(major, 0, 0), true).is_none());
    }
    let mut manifest = release();
    for major in [2, 3, 2] {
        manifest["version"] = json!(format!("{major}.0.0"));
        assert!(Stage::replace(dir, &manifest, Some(b"file")).unwrap().tried);
    }
}

#[test]
fn interrupted_replacement_and_unreadable_state_do_not_produce_a_valid_pair() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let dir = tmp.path();
    assert!(Stage::read(dir).is_none());
    Stage::replace(dir, &release(), Some(b"test")).unwrap();
    let state = dir.join("state.json");
    let lock = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&state)
        .unwrap();
    let mut next = release();
    next["version"] = json!("3.0.0");
    assert!(Stage::replace(dir, &next, Some(b"other")).is_err());
    drop(lock);
    assert_eq!(fs::read(dir.join("setup.exe")).unwrap(), b"other");
    let old = Stage::read(dir).unwrap();
    assert_eq!(old.release["version"], "2.0.0");
    let update = updater().restore_update(old.release).unwrap().unwrap();
    assert!(verified(dir, &update).is_none());
    for text in ["{", r#"{"release":{},"tried":true}"#] {
        fs::write(&state, text).unwrap();
        assert!(Stage::read(dir).is_none());
    }
}

struct Held(Child);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn reader(image: &Path, file: &Path, ready: &Path) -> Held {
    let mut child = Held(
        Command::new(image)
            .args([
                "--exact",
                "restart_manager_recognises_the_image_and_other_file_users",
            ])
            .env("TAVLUK_TEST_FILE", file)
            .env("TAVLUK_TEST_READY", ready)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let start = Instant::now();
    while !ready.exists() {
        assert!(child.0.try_wait().unwrap().is_none());
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(20));
    }
    child
}

#[test]
fn restart_manager_recognises_the_image_and_other_file_users() {
    if let Some(path) = std::env::var_os("TAVLUK_TEST_FILE") {
        let _file = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(path)
            .unwrap();
        fs::write(std::env::var_os("TAVLUK_TEST_READY").unwrap(), b"ready").unwrap();
        let _ = io::stdin().read(&mut [0]);
        return;
    }
    let tmp = tempfile::tempdir_in("target").unwrap();
    let dir = std::path::absolute(tmp.path()).unwrap();
    let install = dir.join("Tavluk");
    fs::create_dir_all(install.join("resources")).unwrap();
    let setup = install.join("resources").join("setup.exe");
    let other = dir.join("reader.exe");
    let exe = std::env::current_exe().unwrap();
    fs::copy(&exe, &setup).unwrap();
    fs::copy(&exe, &other).unwrap();
    let _ours = File::create(install.join("ours")).unwrap();
    assert!(in_use(&install).unwrap().is_empty());

    let child = reader(&other, &setup, &dir.join("ready"));
    assert!(File::options().write(true).open(&setup).is_err());
    assert!(running_installer(&setup).is_none());
    assert_eq!(in_use(&install).unwrap(), ["reader.exe"]);
    drop(child);
    let installer = reader(&setup, &other, &dir.join("running"));
    assert_eq!(running_installer(&setup), Some(installer.0.id()));
}

#[test]
fn the_wait_for_file_users_answers_sent_messages() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let dir = std::path::absolute(tmp.path()).unwrap();
    let install = dir.join("Tavluk");
    fs::create_dir(&install).unwrap();
    let file = install.join("held");
    fs::write(&file, b"test").unwrap();
    let child = reader(&std::env::current_exe().unwrap(), &file, &dir.join("ready"));

    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!("Tavluk"),
            WS_CHILD,
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
        .unwrap()
    };
    let handle = window.0 as isize;
    let sender = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        let mut length = 0;
        let sent = unsafe {
            SendMessageTimeoutW(
                HWND(handle as _),
                WM_GETTEXTLENGTH,
                WPARAM(0),
                LPARAM(0),
                SMTO_BLOCK,
                1000,
                Some(&mut length),
            )
        };
        let received = Instant::now();
        drop(child);
        (sent.0, length, received)
    });
    let names = blockers(&install);
    let end = Instant::now();
    let (sent, length, received) = sender.join().unwrap();
    unsafe { DestroyWindow(window).unwrap() };
    assert_ne!(sent, 0);
    assert_eq!(length, 6);
    assert!(received < end);
    assert!(names.unwrap().is_empty());
}

struct TestKey(String);

impl Drop for TestKey {
    fn drop(&mut self) {
        unsafe {
            let _ = RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(&self.0));
        }
    }
}

#[test]
fn only_the_registered_folder_of_the_quoted_uninstaller_matches() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    let path = dir.to_str().unwrap().trim_start_matches(r"\\?\");
    let key = format!(
        r"Software\tavluk-test-{}",
        tmp.path().file_name().unwrap().to_string_lossy()
    );
    assert!(install_folder(&key, &dir).is_none());
    let command = format!(r#""{}\uninstall.exe""#, path.to_uppercase());
    let bytes: Vec<u8> = command
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut handle = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(&key),
            None,
            None,
            REG_OPTION_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut handle,
            None,
        )
        .ok()
        .unwrap();
    }
    let key = TestKey(key);
    unsafe {
        let result = RegSetValueExW(handle, h!("UninstallString"), None, REG_SZ, Some(&bytes));
        RegCloseKey(handle).ok().unwrap();
        result.ok().unwrap();
    }
    assert_eq!(
        install_folder(&key.0, &dir).unwrap(),
        Path::new(&path.to_uppercase())
    );
    assert!(install_folder(&key.0, &dir.join("copy")).is_none());
}
