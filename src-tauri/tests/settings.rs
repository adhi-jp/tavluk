use std::fs;
use tavluk_lib::settings::{Watcher, parse, template};

#[test]
fn agent_text_defaults_to_true_and_accepts_only_booleans() {
    assert!(template().contains("[notifications]\n# enabled = true\n# agent_text = true"));
    assert!(parse("").agent_text);
    for value in [true, false] {
        let s = parse(&format!("[notifications]\nagent_text = {value}"));
        assert!(s.errors.is_empty());
        assert_eq!(s.agent_text, value);
    }
    let s = parse("[notifications]\nagent_text = 'false'\nenabled = false");
    assert!(s.agent_text && !s.enabled);
    assert_eq!(s.errors.len(), 1);
    assert!(s.errors[0].contains("notifications.agent_text"));
}

#[test]
fn invalid_settings_fall_back_independently_and_name_the_key() {
    let s = parse(
        r#"
        [terminal]
        scrollback = -1
        font_size = 19
        line_height = nan
        font_families = ["a", ""]
        size = 9
        [new_tab]
        shell = "cmd"
        directory = 3
        [notifications]
        enabled = "false"
        [other]
    "#,
    );
    assert_eq!(s.terminal.font_size, 19);
    assert_eq!(s.terminal.scrollback, 1000);
    assert_eq!(s.terminal.line_height, 1.);
    assert_eq!(s.terminal.font_families[4], "Segoe UI Emoji");
    assert!(s.enabled);
    assert_eq!(s.errors.len(), 8);
    for name in [
        "terminal.scrollback",
        "terminal.line_height",
        "terminal.font_families",
        "terminal.size",
        "new_tab.shell",
        "new_tab.directory",
        "notifications.enabled",
        "other",
    ] {
        assert!(s.errors.iter().any(|e| e.contains(name)), "{name}");
    }
    assert!(!parse("[terminal\n").errors.is_empty());
}

#[test]
fn creation_is_exclusive_and_live_reload_leaves_user_text_intact() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let mut watcher = Watcher::new(tmp.path());
    assert_eq!(fs::read_to_string(&watcher.path).unwrap(), template());
    assert!(watcher.settings().errors.is_empty());
    assert!(watcher.refresh().unwrap().is_none());
    let text = r#"# user
[terminal]
font_families = ["Not installed", "MS Gothic", "monospace"]
line_height = 1.4
[new_tab]
shell = 'wsl:Ubuntu'
directory = '/home'
[notifications]
enabled = false
"#;
    fs::write(&watcher.path, text).unwrap();
    let s = watcher.refresh().unwrap().unwrap();
    assert!(s.errors.is_empty());
    assert_eq!(s.new_tab.shell, "wsl:Ubuntu");
    assert_eq!(s.new_tab.directory, "/home");
    assert_eq!(s.terminal.font_families[0], "Not installed");
    assert!(!s.enabled);
    assert!(Watcher::new(tmp.path()).settings().errors.is_empty());
    assert_eq!(fs::read_to_string(watcher.path).unwrap(), text);
}

#[test]
fn invalid_utf8_is_preserved_and_reported() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    fs::write(tmp.path().join("tavluk.toml"), [255, 254]).unwrap();
    let mut watcher = Watcher::new(tmp.path());
    let settings = watcher.settings();
    assert!(settings.errors.iter().any(|e| e.contains("tavluk.toml")));
    assert_eq!(fs::read_to_string(&watcher.path).unwrap(), template());
    assert!(watcher.refresh().unwrap().is_none());
    assert_eq!(watcher.settings().errors, settings.errors);
    fs::write(&watcher.path, "[terminal]\nfont_size = 16").unwrap();
    assert!(watcher.refresh().unwrap().unwrap().errors.is_empty());
    let backup = fs::read_dir(tmp.path())
        .unwrap()
        .map(|item| item.unwrap().path())
        .find(|path| path.extension().unwrap() == "broken")
        .unwrap();
    assert_eq!(fs::read(backup).unwrap(), [255, 254]);
}

#[test]
fn syntax_errors_keep_live_settings_but_use_defaults_at_startup() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let path = tmp.path().join("tavluk.toml");
    fs::write(&path, "[terminal").unwrap();
    let mut watcher = Watcher::new(tmp.path());
    let initial = watcher.settings();
    assert_eq!(initial.terminal.scrollback, 1000);
    assert!(initial.errors[0].contains("既定値"));
    fs::write(
        &path,
        "[terminal]\nscrollback = 5000\n[notifications]\nenabled = false",
    )
    .unwrap();
    assert!(watcher.refresh().unwrap().unwrap().errors.is_empty());
    for text in ["[terminal]\nscrollback =", "["] {
        fs::write(&path, text).unwrap();
        let s = watcher.refresh().unwrap().unwrap();
        assert_eq!(s.terminal.scrollback, 5000);
        assert!(!s.enabled);
        assert_eq!(s.errors.len(), 1);
        assert!(s.errors[0].contains("現在の設定"));
    }
    fs::write(&path, "[terminal]\nscrollback = 1").unwrap();
    let s = watcher.refresh().unwrap().unwrap();
    assert_eq!(s.terminal.scrollback, 1);
    assert!(s.enabled && s.errors.is_empty());
}

#[test]
fn directory_form_is_checked_before_existence() {
    let missing = format!(r"{}\missing-folder", env!("CARGO_MANIFEST_DIR"));
    let s = parse(&format!(
        "[new_tab]\nshell = 'powershell'\ndirectory = '{missing}'"
    ));
    assert!(s.errors.is_empty());
    assert_eq!(s.new_tab.directory, missing);
    assert!(s.new_tab.validate().is_err());
    let relative = parse("[new_tab]\ndirectory = 'relative'");
    assert_eq!(relative.new_tab.directory, "~");
    assert!(relative.errors[0].contains("new_tab.directory"));
}
