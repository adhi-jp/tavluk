use serde_json::{Value, json};
use std::{fs, path::PathBuf, sync::LazyLock};
use tavluk_lib::{
    settings::Watcher,
    settings_edit::agent::{Edit, Field, Refused, Shells, prepare, project, save},
};

static FIXTURE: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("fixtures/settings_agent.json")).unwrap());

fn fixture(name: &str) -> &'static str {
    FIXTURE[name].as_str().unwrap()
}

struct SettingsFile {
    _dir: tempfile::TempDir,
    path: PathBuf,
    watcher: Watcher,
}

impl SettingsFile {
    fn new() -> Self {
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let path = dir.path().join("tavluk.toml");
        fs::write(&path, fixture("source")).unwrap();
        let watcher = Watcher::new(dir.path());
        Self {
            _dir: dir,
            path,
            watcher,
        }
    }

    fn contents(&self) -> String {
        fs::read_to_string(&self.path).unwrap()
    }
}

fn setting(name: &str, value: Value) -> Edit {
    Edit::Setting {
        field: Field::parse(name).unwrap(),
        value,
    }
}

fn profile(name: &str, shell: Option<&str>, directory: Option<&str>) -> Edit {
    Edit::CreateProfile {
        icon: None,
        name: name.into(),
        command: Some(fixture("command").into()),
        shell: shell.map(String::from),
        directory: directory.map(String::from),
    }
}

#[test]
fn a_projection_exposes_only_requested_effective_values() {
    let file = SettingsFile::new();
    let expected = FIXTURE["proj"].as_object().unwrap();
    let scope: Vec<_> = expected
        .keys()
        .map(|name| Field::parse(name).unwrap())
        .collect();
    let shown = serde_json::to_value(project(&file.watcher, &scope).unwrap()).unwrap();
    assert_eq!(shown, FIXTURE["proj"]);
    for protected in FIXTURE["protected"].as_array().unwrap() {
        assert!(!shown.to_string().contains(protected.as_str().unwrap()));
    }
    for unknown in FIXTURE["unknown_fields"].as_array().unwrap() {
        assert_eq!(
            Field::parse(unknown.as_str().unwrap()),
            Err(Refused::Refused)
        );
    }
    fs::write(&file.path, fixture("malformed_source")).unwrap();
    assert_eq!(project(&file.watcher, &scope), Err(Refused::Refused));
}

#[test]
fn approval_includes_every_effective_shortcut_change_and_keeps_other_text() {
    let mut file = SettingsFile::new();
    let shells = Shells::default();
    let pending = prepare(
        &file.watcher,
        setting("keys.open_image", json!(["Ctrl+Shift+D"])),
        &shells,
    )
    .unwrap();
    let shown = serde_json::to_value(pending.preview()).unwrap();
    assert_eq!(
        shown["changes"],
        json!([
            { "field": "keys.open_image", "before": ["Ctrl+Shift+O"], "after": ["Ctrl+Shift+D"] },
            { "field": "keys.duplicate_tab", "before": ["Ctrl+Shift+D"], "after": [] },
        ])
    );
    assert_eq!(file.contents(), fixture("source"));
    save(&mut file.watcher, pending, &shells, || true).unwrap();
    assert_eq!(file.contents(), fixture("shortcut_changed_source"));
}

#[test]
fn rejects_invalid_and_duplicate_keys_and_applies_limits() {
    let mut file = SettingsFile::new();
    let shells = Shells::default();
    for shortcut in FIXTURE["rejected_shortcuts"].as_array().unwrap() {
        assert!(
            prepare(
                &file.watcher,
                setting("keys.paste", json!([shortcut])),
                &shells
            )
            .is_err()
        );
    }
    for value in [
        json!(["Ctrl+Alt+Z"]),
        json!(["Ctrl+Shift+D", "Ctrl+Shift+D"]),
    ] {
        assert!(prepare(&file.watcher, setting("keys.paste", value), &shells).is_err());
    }
    assert!(
        prepare(
            &file.watcher,
            setting("terminal.font_size", json!(97)),
            &shells
        )
        .is_err()
    );
    assert!(
        prepare(
            &file.watcher,
            setting("terminal.line_height", json!(0.99)),
            &shells
        )
        .is_err()
    );
    assert!(
        prepare(
            &file.watcher,
            setting("app.font_families", json!([])),
            &shells
        )
        .is_err()
    );
    let pending = prepare(
        &file.watcher,
        setting("terminal.line_height", json!(1)),
        &shells,
    )
    .unwrap();
    save(&mut file.watcher, pending, &shells, || true).unwrap();
    let pending = prepare(&file.watcher, setting("keys.new_tab", Value::Null), &shells).unwrap();
    let shown = serde_json::to_value(pending.preview()).unwrap();
    assert_eq!(shown["will_be_explicit"], false);
    assert_eq!(shown["changes"][0]["after"], json!(["Ctrl+Shift+T"]));
    assert_eq!(
        shown["changes"][1]["after"],
        json!(["Ctrl+Alt+Z", "Alt+F9"])
    );
    save(&mut file.watcher, pending, &shells, || true).unwrap();
}

#[test]
fn a_profile_review_shows_the_full_command_and_pins_the_shell() {
    let mut file = SettingsFile::new();
    let shells = Shells::default();
    let name = fixture("new_name");
    let pending = prepare(&file.watcher, profile(name, None, None), &shells).unwrap();
    let shown = serde_json::to_value(pending.preview()).unwrap();
    assert_eq!(
        shown,
        json!({
            "type": "profile",
            "name": name,
            "shell": "powershell",
            "place": {
                "type": "active_tab_with_fallback",
                "fallback": { "type": "new_tab", "directory": fixture("fallback") }
            },
            "escaped_command": fixture("escaped_command")
        })
    );
    assert_eq!(file.contents(), fixture("source"));
    save(&mut file.watcher, pending, &shells, || true).unwrap();
    assert!(file.contents().contains(fixture("profile_blocks")));
    let sentinel = file.path.with_file_name(fixture("sentinel"));
    assert!(!sentinel.exists());
    let restart = Watcher::new(file.path.parent().unwrap());
    let settings = restart.settings();
    let saved = settings.profiles.last().unwrap();
    assert_eq!(saved.name, name);
    assert_eq!(saved.command.as_deref(), Some(fixture("command")));
    assert_eq!(saved.shell.as_deref(), Some("powershell"));
    assert_eq!(saved.directory, None);
    assert!(!sentinel.exists());
    assert!(prepare(&file.watcher, profile(name, None, None), &shells).is_err());
}

#[test]
fn appending_a_profile_preserves_existing_icons_and_adds_none() {
    let mut file = SettingsFile::new();
    let line = "icon = 'rgba:AA==' # a";
    let text = fixture("source").replacen("[[profiles]]", &format!("[[profiles]]\n{line}"), 1);
    fs::write(&file.path, text).unwrap();
    let shells = Shells::default();
    let edit = profile(fixture("new_name"), None, None);
    let pending = prepare(&file.watcher, edit, &shells).unwrap();
    save(&mut file.watcher, pending, &shells, || true).unwrap();
    assert!(file.contents().contains(line));
    let restart = Watcher::new(file.path.parent().unwrap());
    let settings = restart.settings();
    assert_eq!(settings.profiles[2].icon.as_deref(), Some("rgba:AA=="));
    assert!(settings.profiles.last().unwrap().icon.is_none());
}

#[test]
fn collisions_and_unverified_paths_are_refused_without_changing_the_file() {
    let file = SettingsFile::new();
    let shells = Shells::default();
    for name in FIXTURE["collision_names"].as_array().unwrap() {
        assert!(
            prepare(
                &file.watcher,
                profile(name.as_str().unwrap(), None, None),
                &shells
            )
            .is_err()
        );
    }
    for path in FIXTURE["dirs"].as_array().unwrap() {
        assert!(
            prepare(
                &file.watcher,
                profile(fixture("new_name"), None, path.as_str()),
                &shells
            )
            .is_err()
        );
    }
    let pending = prepare(
        &file.watcher,
        profile(fixture("new_name"), None, Some("~")),
        &shells,
    )
    .unwrap();
    let shown = serde_json::to_value(pending.preview()).unwrap();
    assert_eq!(shown["place"], json!({ "type": "home" }));
    assert_eq!(file.contents(), fixture("source"));
}

#[test]
fn a_change_to_the_default_shell_or_conversation_requires_fresh_review() {
    let mut file = SettingsFile::new();
    let shells = Shells::default();
    let pending = prepare(
        &file.watcher,
        profile(fixture("new_name"), None, None),
        &shells,
    )
    .unwrap();
    let edited = file
        .contents()
        .replace("shell = \"powershell\"", "shell = \"wsl\"");
    fs::write(&file.path, &edited).unwrap();
    assert_eq!(
        save(&mut file.watcher, pending, &shells, || true),
        Err(Refused::Refused)
    );
    assert_eq!(file.contents(), edited);

    fs::write(&file.path, fixture("source")).unwrap();
    let pending = prepare(
        &file.watcher,
        setting("terminal.font_size", json!(20)),
        &shells,
    )
    .unwrap();
    let mut checks = 0;
    let refused = save(&mut file.watcher, pending, &shells, || {
        checks += 1;
        checks == 1
    });
    assert_eq!(refused, Err(Refused::Refused));
    assert_eq!(checks, 2);
    assert_eq!(file.contents(), fixture("source"));
    assert_eq!(
        fs::read_dir(file.path.parent().unwrap()).unwrap().count(),
        1
    );
}

#[test]
fn replacement_during_save_needs_new_approval() {
    let mut file = SettingsFile::new();
    let shells = Shells::default();
    let pending = prepare(
        &file.watcher,
        setting("terminal.font_size", json!(20)),
        &shells,
    )
    .unwrap();
    let path = file.path.clone();
    let editor = path.with_extension("editor");
    let outside = format!("{}{}", fixture("changed_elsewhere"), fixture("source"));
    let mut checks = 0;
    let refused = save(&mut file.watcher, pending, &shells, || {
        checks += 1;
        if checks == 2 {
            fs::write(&editor, &outside).unwrap();
            fs::rename(&editor, &path).unwrap();
        }
        true
    });
    assert_eq!(refused, Err(Refused::Refused));
    assert_eq!(file.contents(), outside);
}

#[test]
fn wsl_default_is_bound_using_desktop_information_and_rechecked() {
    let mut file = SettingsFile::new();
    let names = FIXTURE["wsl_names"].as_array().unwrap();
    let first_name = names[0].as_str().unwrap();
    let second_name = names[1].as_str().unwrap();
    let distributions = [first_name.into(), second_name.into()];
    let first = Shells {
        distributions: &distributions,
        default_distribution: Some(first_name),
    };
    let second = Shells {
        distributions: &distributions,
        default_distribution: Some(second_name),
    };
    let pending = prepare(
        &file.watcher,
        profile(fixture("new_name"), Some("wsl"), None),
        &first,
    )
    .unwrap();
    let shown = serde_json::to_value(pending.preview()).unwrap();
    let fixed = format!("wsl:{first_name}");
    assert_eq!(shown["shell"], fixed);
    assert_eq!(shown["place"]["fallback"], json!({ "type": "home" }));
    assert_eq!(
        save(&mut file.watcher, pending, &second, || true),
        Err(Refused::Refused)
    );
    assert_eq!(file.contents(), fixture("source"));
    let pending = prepare(
        &file.watcher,
        profile(fixture("new_name"), Some(fixed.as_str()), None),
        &second,
    )
    .unwrap();
    save(&mut file.watcher, pending, &second, || true).unwrap();
    assert_eq!(
        file.watcher
            .settings()
            .profiles
            .last()
            .unwrap()
            .shell
            .as_deref(),
        Some(fixed.as_str())
    );
}

#[test]
fn the_approved_edit_preserves_the_byte_order_mark_and_line_endings() {
    let mut file = SettingsFile::new();
    let shells = Shells::default();
    let source = format!("\u{feff}{}", fixture("source").replace('\n', "\r\n"));
    fs::write(&file.path, &source).unwrap();
    let pending = prepare(
        &file.watcher,
        setting("terminal.font_size", json!(20)),
        &shells,
    )
    .unwrap();
    save(&mut file.watcher, pending, &shells, || true).unwrap();
    assert_eq!(
        file.contents(),
        source.replace("font_size = 18", "font_size = 20")
    );
    let mixed = source.replacen("\r\n", "\n", 1);
    fs::write(&file.path, &mixed).unwrap();
    assert!(
        prepare(
            &file.watcher,
            setting("terminal.font_size", json!(20)),
            &shells
        )
        .is_err()
    );
    assert_eq!(file.contents(), mixed);
}

#[test]
fn disabling_access_takes_effect_before_the_next_watcher_poll() {
    let mut file = SettingsFile::new();
    let scope = [Field::parse("terminal.font_size").unwrap()];
    let shells = Shells::default();
    assert!(project(&file.watcher, &scope).is_ok());
    let edit = || setting("terminal.font_size", json!(20));
    let pending = prepare(&file.watcher, edit(), &shells).unwrap();
    let disabled = file
        .contents()
        .replace("settings = true", "settings = false");
    fs::write(&file.path, &disabled).unwrap();
    assert_eq!(project(&file.watcher, &scope), Err(Refused::Refused));
    assert!(prepare(&file.watcher, edit(), &shells).is_err());
    assert!(save(&mut file.watcher, pending, &shells, || true).is_err());
    assert_eq!(file.contents(), disabled);
}

#[test]
fn profile_icons_preserve_commands_comments_and_unrelated_rows() {
    let mut file = SettingsFile::new();
    let target = "Example";
    let icon = r#"glyph:["A","NF",-12,5,75]"#;
    for row in [
        format!("[[profiles]]\nname = '{target}'\ncommand = 'cmd'\nicon = '{icon}' # xyz\n"),
        format!("profiles = [{{name='{target}', icon='{icon}', command='cmd'}}]\n"),
    ] {
        let source = format!("{row}[agents]\nsettings=true\n");
        fs::write(&file.path, &source).unwrap();
        for value in [json!({"y":-6}), json!({"clear":true})] {
            let pending = prepare(
                &file.watcher,
                Edit::ProfileIcon {
                    name: target.into(),
                    value,
                },
                &Shells::default(),
            )
            .unwrap();
            let preview = serde_json::to_value(pending.preview()).unwrap();
            assert_eq!(preview["target"], "profile");
            assert_eq!(preview["name"], target);
            assert!(preview.get("command").is_none());
            save(&mut file.watcher, pending, &Shells::default(), || true).unwrap();
            let saved = file.contents();
            assert_eq!(saved.contains("# xyz"), source.contains("# xyz"));
            let profile = &tavluk_lib::settings::parse(&saved).profiles[2];
            assert_eq!(profile.command.as_deref(), Some("cmd"));
            assert_eq!(json!(profile.icon), preview["after"]);
        }
        assert!(!file.contents().contains("icon"));
    }
}

#[test]
fn profile_icon_rejects_ambiguous_names_and_can_override_a_builtin() {
    let mut file = SettingsFile::new();
    let edit = |name: &str| Edit::ProfileIcon {
        name: name.into(),
        value: json!({"character":"A"}),
    };
    let shells = Shells::default();
    for source in [
        "profiles = [{name='A'},{name='a'}]",
        "profiles = [{name='A',icon=2}]",
        r#"profiles = [{name='A',icon="glyph:[\"A\",\t\"\"]"}]"#,
        "profiles = [{name='A',command=true}]",
        "profiles = [{name='B'}]",
    ] {
        fs::write(&file.path, format!("{source}\n[agents]\nsettings=true\n")).unwrap();
        assert!(prepare(&file.watcher, edit("A"), &shells).is_err());
    }
    fs::write(&file.path, fixture("source")).unwrap();
    let pending = prepare(&file.watcher, edit("Codex"), &shells).unwrap();
    save(&mut file.watcher, pending, &shells, || true).unwrap();
    let saved = file.contents();
    let profiles = tavluk_lib::settings::parse(&saved).profiles;
    assert_eq!(profiles[1].command.as_deref(), Some("codex"));
    assert_eq!(profiles[1].icon.as_deref(), Some(r#"glyph:["A",""]"#));
    assert!(profiles[1].shell.is_none());
    let pending = prepare(&file.watcher, edit(&profiles[0].name), &shells).unwrap();
    let changed = format!("{saved}\n# x\n");
    fs::write(&file.path, &changed).unwrap();
    assert!(save(&mut file.watcher, pending, &shells, || true).is_err());
    assert_eq!(file.contents(), changed);
}
