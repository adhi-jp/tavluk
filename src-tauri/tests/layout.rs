#[path = "fixtures/strings.rs"]
mod test_data;

static STRINGS: test_data::Strings = test_data::Strings::new(include_str!("fixtures/layout.json"));

use serde_json::json;
use std::fs;
use tavluk_lib::{
    language::Locale,
    layout::{Bounds, Layout, Store},
};

fn layout() -> Layout {
    serde_json::from_value(json!({
        "version":1,"active":4,"sidebarWidth":285,
        "groups":[{"id":9,"name":STRINGS.get("user_group_name"),"collapsed":true,"tabs":[
            {"id":4,"name":"A","shell":"wsl:Ubuntu","directory":"/tmp/a b","command":"ls"},
            {"id":2,"name":"B","shell":"powershell","directory":"~"}
        ]}]
    }))
    .unwrap()
}

#[test]
fn replacement_preserves_order_commands_and_window() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let path = tmp.path();
    let mut store = Store::load(path);
    let bounds = Bounds {
        x: -1450,
        y: 50,
        width: 1000,
        height: 600,
        maximized: false,
    };
    store.update(layout()).unwrap();
    store.flush(Some(bounds)).unwrap();
    let mut changed = layout();
    assert_eq!(changed.preview_width, 420);
    changed.preview_width = 510;
    changed.groups[0].tabs.reverse();
    changed.groups[0].tabs[0].kind = Some("notices".into());
    store.update(changed).unwrap();
    store.flush(None).unwrap();
    let mut loaded = Store::load(path);
    let current = loaded.current.take().unwrap();
    assert_eq!(current.window, Some(bounds));
    assert_eq!(current.preview_width, 510);
    assert!(current.groups[0].collapsed);
    assert_eq!(current.groups[0].tabs[1].command.as_deref(), Some("ls"));
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(path.join("layout.json")).unwrap()).unwrap();
    let tabs = &saved["groups"][0]["tabs"];
    assert_eq!(tabs[0]["kind"], "notices");
    assert!(tabs[1].get("kind").is_none());
    assert_eq!(
        &serde_json::to_value(&current.groups[0].tabs).unwrap(),
        tabs
    );
    assert_eq!(current.active, Some(4));
    assert_eq!(fs::read_dir(path).unwrap().count(), 1);
}

#[test]
fn icons_survive_a_restart_and_clear_independently() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let mut store = Store::load(tmp.path());
    let mut current = layout();
    let group = &mut current.groups[0];
    assert!(group.icon.is_none() && group.tabs[0].icon.is_none());
    let glyph = r#"glyph:["A",""]"#;
    group.icon = Some(glyph.into());
    group.tabs[0].icon = Some("rgba:AA==".into());
    store.update(current).unwrap();
    store.flush(None).unwrap();

    let mut current = Store::load(tmp.path()).current.unwrap();
    let group = &mut current.groups[0];
    assert_eq!(group.icon.as_deref(), Some(glyph));
    assert_eq!(group.tabs[0].icon.as_deref(), Some("rgba:AA=="));
    group.icon = None;
    let saved = serde_json::to_value(current).unwrap();
    let group = &saved["groups"][0];
    assert!(group.get("icon").is_none());
    assert_eq!(group["tabs"][0]["icon"], "rgba:AA==");
    assert!(group["tabs"][1].get("icon").is_none());
}

#[test]
fn unexpected_icon_types_do_not_invalidate_the_layout() {
    let mut data = serde_json::to_value(layout()).unwrap();
    data["groups"][0]["icon"] = json!({"unknown": true});
    data["groups"][0]["tabs"][0]["icon"] = json!(42);
    let current: Layout = serde_json::from_value(data).unwrap();
    current.validate().unwrap();
    assert!(current.groups[0].icon.is_none());
    assert!(current.groups[0].tabs[0].icon.is_none());
    assert_eq!(current.groups[0].tabs[0].command.as_deref(), Some("ls"));
}

#[test]
fn name_marks_are_optional_and_survive_a_restart() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let path = tmp.path().join("layout.json");
    let mut value = serde_json::to_value(layout()).unwrap();
    assert!(value["groups"][0].get("autoName").is_none());
    assert!(value["groups"][0]["tabs"][0].get("autoName").is_none());
    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    let mut store = Store::load(tmp.path());
    assert!(store.current.is_some());

    value["groups"][0]["autoName"] = json!(true);
    value["groups"][0]["tabs"][0]["autoName"] = json!(false);
    store
        .update(serde_json::from_value(value).unwrap())
        .unwrap();
    store.flush(None).unwrap();
    let current = Store::load(tmp.path()).current.unwrap();
    let saved = serde_json::to_value(&current).unwrap();
    assert_eq!(saved["groups"][0]["autoName"], true);
    assert_eq!(saved["groups"][0]["tabs"][0]["autoName"], false);
    assert!(saved["groups"][0]["tabs"][1].get("autoName").is_none());
}

#[test]
fn corrupt_unsupported_or_inconsistent_files_are_preserved_and_reported() {
    let mut duplicate = layout();
    duplicate.groups[0].tabs[0].id = 2;
    let mut unsupported = layout();
    unsupported.version += 1;
    let mut missing = layout();
    missing.active = Some(99);
    let mut unknown = serde_json::to_value(layout()).unwrap();
    unknown["groups"][0]["tabs"][0]["kind"] = json!("unknown");
    for bytes in [
        b"{".to_vec(),
        serde_json::to_vec(&duplicate).unwrap(),
        serde_json::to_vec(&unsupported).unwrap(),
        serde_json::to_vec(&missing).unwrap(),
        serde_json::to_vec(&unknown).unwrap(),
    ] {
        let tmp = tempfile::tempdir_in("target").unwrap();
        let path = tmp.path().join("layout.json");
        fs::write(&path, &bytes).unwrap();
        let mut store = Store::load(tmp.path());
        assert!(store.current.is_none());
        let warning = store.warning.as_ref().unwrap();
        assert!(!path.exists());
        let backup = fs::read_dir(tmp.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        for locale in [Locale::En, Locale::Ja] {
            assert!(warning.in_locale(locale).contains(backup.to_str().unwrap()));
        }
        assert_ne!(warning.in_locale(Locale::En), warning.in_locale(Locale::Ja));
        store.update(layout()).unwrap();
        store.flush(None).unwrap();
        assert_eq!(fs::read(backup).unwrap(), bytes);
    }
}

#[test]
fn the_reason_for_preserving_an_invalid_layout_uses_the_same_language_as_the_warning() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let path = tmp.path().join("layout.json");
    let mut layout = layout();
    layout.version = 0;
    fs::write(path, serde_json::to_vec(&layout).unwrap()).unwrap();
    let store = Store::load(tmp.path());
    let warning = serde_json::to_value(store.warning.unwrap()).unwrap();
    for (locale, catalog) in [
        ("en", include_str!("../i18n/en.json")),
        ("ja", include_str!("../i18n/ja.json")),
    ] {
        let catalog: serde_json::Value = serde_json::from_str(catalog).unwrap();
        let reason = catalog["layout"]["InvalidLayout"].as_str().unwrap();
        assert!(warning[locale].as_str().unwrap().contains(reason));
    }
}

#[test]
fn failed_backup_prevents_overwriting_original() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let path = tmp.path().join("layout.json");
    fs::create_dir(&path).unwrap();
    let mut store = Store::load(tmp.path());
    assert!(store.warning.is_some());
    store.update(layout()).unwrap();
    assert!(store.flush(None).is_err());
    assert!(path.is_dir());
}
