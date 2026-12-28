#[path = "fixtures/strings.rs"]
mod test_data;

static STRINGS: test_data::Strings = test_data::Strings::new(include_str!("fixtures/folders.json"));

use serde_json::{Value, json};
use std::fs;
use tavluk_lib::{
    folders::{Decision, Store},
    language::Locale,
    paths::Environment,
    shell::Profile,
};

fn decision(environment: Environment, path: &str, trusted: bool) -> Decision {
    Decision {
        environment,
        path: path.into(),
        trusted,
    }
}

fn wsl(name: &str) -> Environment {
    Environment::Wsl(name.into())
}

fn place(shell: &str, directory: &str) -> Profile {
    Profile {
        shell: shell.into(),
        directory: directory.into(),
    }
}

fn recent(store: &Store) -> Vec<(String, String)> {
    store
        .recent()
        .into_iter()
        .map(|p| (p.shell, p.directory))
        .collect()
}

#[test]
fn decisions_and_recent_folders_survive_a_restart() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let path = tmp.path().join("folders.json");
    let store = Store::load(tmp.path());
    assert!(store.warning.is_none() && store.recent().is_empty());
    assert_eq!(
        store.decision(&Environment::Windows, STRINGS.get("trusted_unicode_path")),
        None
    );
    assert!(!path.exists());
    store
        .decide(decision(
            Environment::Windows,
            STRINGS.get("trusted_unicode_path"),
            true,
        ))
        .unwrap();
    store
        .remember(
            place("wsl:Ubuntu", "/home/u/dev/app/web"),
            Some(decision(wsl("Ubuntu"), "/home/u/dev/app", true)),
        )
        .unwrap();
    store
        .decide(decision(wsl("Ubuntu"), "/home/u/other", false))
        .unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        saved,
        json!({
            "decisions": [
                {"environment": "windows", "path": STRINGS.get("trusted_unicode_path"), "trusted": true},
                {"environment": {"wsl": "Ubuntu"}, "path": "/home/u/dev/app", "trusted": true},
                {"environment": {"wsl": "Ubuntu"}, "path": "/home/u/other", "trusted": false},
            ],
            "recent": [{"shell": "wsl:Ubuntu", "directory": "/home/u/dev/app/web"}],
        })
    );
    let store = Store::load(tmp.path());
    assert!(store.warning.is_none());
    for (environment, path, expected) in [
        (
            Environment::Windows,
            STRINGS.get("trusted_unicode_path"),
            Some(true),
        ),
        (
            Environment::Windows,
            STRINGS.get("differently_cased_unicode_path"),
            None,
        ),
        (Environment::Windows, r"C:\Dev", None),
        (
            Environment::Windows,
            STRINGS.get("unicode_subdirectory"),
            None,
        ),
        (wsl("ubuntu"), "/home/u/dev/app", Some(true)),
        (wsl("Ubuntu"), "/home/u/dev/App", None),
        (wsl("Ubuntu"), "/home/u/other", Some(false)),
        (wsl("Debian"), "/home/u/dev/app", None),
        (Environment::Windows, "/home/u/dev/app", None),
    ] {
        assert_eq!(store.decision(&environment, path), expected, "{path}");
    }
    assert_eq!(
        recent(&store),
        [("wsl:Ubuntu".into(), "/home/u/dev/app/web".into())]
    );
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
}

#[test]
fn a_later_decision_replaces_the_earlier_one_for_the_same_folder() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let store = Store::load(tmp.path());
    for (name, path, trusted) in [
        ("Ubuntu", "/app", true),
        ("Ubuntu", "/App", true),
        ("UBUNTU", "/app", false),
    ] {
        store.decide(decision(wsl(name), path, trusted)).unwrap();
        assert_eq!(store.decision(&wsl("ubuntu"), path), Some(trusted));
    }
    let saved: Value =
        serde_json::from_slice(&fs::read(tmp.path().join("folders.json")).unwrap()).unwrap();
    assert_eq!(saved["decisions"].as_array().unwrap().len(), 2);
}

#[test]
fn recent_folders_are_listed_once_and_only_the_last_hundred_stay() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let store = Store::load(tmp.path());
    let open = |shell: &str, directory: &str| store.remember(place(shell, directory), None);
    open("pwsh", "~").unwrap();
    assert!(!tmp.path().join("folders.json").exists());
    for (shell, directory) in [
        ("pwsh", r"C:\App"),
        ("wsl:Ubuntu", "/app"),
        ("wsl:Ubuntu", "/App"),
        ("wsl", "/app"),
        ("powershell", r"c:\APP"),
        ("wsl:UBUNTU", "/app"),
    ] {
        open(shell, directory).unwrap();
    }
    assert_eq!(
        recent(&store),
        [
            ("wsl:UBUNTU", "/app"),
            ("powershell", r"c:\APP"),
            ("wsl", "/app"),
            ("wsl:Ubuntu", "/App"),
        ]
        .map(|(shell, directory)| (shell.into(), directory.into()))
    );
    for n in 1..=101 {
        open("pwsh", &format!(r"C:\{n}")).unwrap();
    }
    let list = Store::load(tmp.path()).recent();
    assert_eq!(list.len(), 100);
    assert_eq!(list[0].directory, r"C:\101");
    assert_eq!(list[99].directory, r"C:\2");
}

#[test]
fn missing_lists_and_unknown_fields_are_accepted() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let path = tmp.path().join("folders.json");
    fs::write(&path, r#"{"later": 1}"#).unwrap();
    let store = Store::load(tmp.path());
    assert!(store.warning.is_none() && store.recent().is_empty());
    fs::write(
        &path,
        r#"{"decisions": [{"environment": "windows", "path": "C:\\a", "trusted": true, "later": 1}]}"#,
    )
    .unwrap();
    let store = Store::load(tmp.path());
    assert!(store.warning.is_none());
    assert_eq!(store.decision(&Environment::Windows, r"C:\a"), Some(true));
}

#[test]
fn an_unreadable_file_is_kept_and_leaves_every_folder_undecided() {
    for bytes in [
        &b"{"[..],
        &[255, 254],
        br#"{"decisions": [{"environment": "windows", "path": "C:\\a", "trusted": true}, 1]}"#,
        br#"{"recent": 1}"#,
    ] {
        let tmp = tempfile::tempdir_in("target").unwrap();
        let path = tmp.path().join("folders.json");
        fs::write(&path, bytes).unwrap();
        let store = Store::load(tmp.path());
        let warning = store.warning.as_ref().unwrap();
        for locale in [Locale::En, Locale::Ja] {
            assert!(warning.in_locale(locale).contains("folders.json"));
        }
        assert_ne!(warning.in_locale(Locale::En), warning.in_locale(Locale::Ja));
        assert_eq!(store.decision(&Environment::Windows, r"C:\a"), None);
        assert!(!path.exists());
        let backup = fs::read_dir(tmp.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        store
            .decide(decision(Environment::Windows, r"C:\a", true))
            .unwrap();
        assert!(path.exists());
        assert_eq!(fs::read(backup).unwrap(), bytes);
    }
}

#[test]
fn a_decision_holds_until_the_end_if_the_file_cannot_be_written() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let blocked = tmp.path().join("folders.json");
    fs::create_dir(&blocked).unwrap();
    let missing = tmp.path().join("missing");
    for (dir, warned, file) in [
        (tmp.path(), true, "folders.json"),
        // Nothing to keep here: only the write fails.
        (&missing, false, STRINGS.get("save_failed_fragment")),
    ] {
        let store = Store::load(dir);
        assert_eq!(store.warning.is_some(), warned);
        let error = store
            .remember(
                place("pwsh", r"C:\a"),
                Some(decision(Environment::Windows, r"C:\a", true)),
            )
            .unwrap_err();
        assert!(error.contains(file), "{error}");
        assert_eq!(store.decision(&Environment::Windows, r"C:\a"), Some(true));
        assert_eq!(store.recent().len(), 1);
        assert_eq!(
            Store::load(dir).decision(&Environment::Windows, r"C:\a"),
            None
        );
    }
    assert!(blocked.is_dir());
}
