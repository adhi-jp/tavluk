use serde_json::{Value, json};
use std::fs;
use tavluk_lib::{
    ai::Service,
    settings::{Watcher, parse, template},
    settings_edit::Change,
};

const KEYS: [&str; 5] = [
    "notifications.sound_question",
    "notifications.sound_blocked",
    "notifications.sound_done",
    "notifications.sound_error",
    "notifications.sound_message",
];
const VOLUME: &str = "notifications.sound_volume";

#[test]
fn old_notification_settings_keep_their_mute_and_all_sounds_start_off() {
    let settings = serde_json::to_value(parse("[notifications]\nenabled = false")).unwrap();
    assert_eq!(settings["enabled"], false);
    assert_eq!(settings["sound_volume"], 40);
    assert!(template().contains("# sound_volume = 40"));
    assert_eq!(
        settings["sounds"],
        json!({"question":false, "blocked":false, "done":false, "error":false, "message":false})
    );
}

#[test]
fn notification_sound_volume_requires_an_integer_from_zero_to_a_hundred() {
    for volume in [0, 40, 85, 100] {
        let settings = parse(&format!("[notifications]\nsound_volume = {volume}"));
        assert_eq!(settings.sound_volume, volume);
        assert!(settings.errors.is_empty());
    }
    for invalid in ["-1", "101", "40.0", "40.5", "true", "'60'"] {
        let settings = parse(&format!("[notifications]\nsound_volume = {invalid}"));
        assert_eq!(settings.sound_volume, 40);
        assert_eq!(settings.errors.len(), 1);
    }
}

#[test]
fn saving_volume_checks_its_own_stamp_and_preserves_other_notification_settings() {
    let directory = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let path = directory.path().join("tavluk.toml");
    let original = "[notifications]\nsound_volume = 40 # quiet\nsound_question = false\n";
    fs::write(&path, original).unwrap();
    let ai = Service::new(directory.path());
    let mut watcher = Watcher::new(directory.path());
    let form = watcher.form(&ai);
    assert_eq!(form.defaults[VOLUME], 40);
    assert_eq!(form.values[VOLUME], 40);
    let edit = |value: Value, stamp: &str| -> Change {
        serde_json::from_value(json!({
            "values": { (VOLUME): value },
            "stamps": { (VOLUME): stamp },
        }))
        .unwrap()
    };

    for bad in [json!(-1), json!(101), json!(40.0), json!(true), json!("60")] {
        let result = watcher
            .save(&ai, &edit(bad, form.stamps[VOLUME].as_str()))
            .unwrap();
        assert_eq!(result.invalid, [VOLUME]);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }

    let changed = original
        .replace("40 # quiet", "75 # quiet")
        .replace("false", "true");
    fs::write(&path, &changed).unwrap();
    let conflict = watcher
        .save(&ai, &edit(json!(0), form.stamps[VOLUME].as_str()))
        .unwrap();
    assert_eq!(conflict.changed, [VOLUME]);
    assert_eq!(conflict.form.values[VOLUME], 75);
    assert_eq!(fs::read_to_string(&path).unwrap(), changed);

    let result = watcher
        .save(&ai, &edit(json!(0), conflict.form.stamps[VOLUME].as_str()))
        .unwrap();
    let settings = result.saved.unwrap();
    assert_eq!(settings.sound_volume, 0);
    assert!(settings.sounds.question);
    assert_eq!(result.form.values[VOLUME], 0);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        changed.replace("75 # quiet", "0 # quiet")
    );
}

#[test]
fn notification_sounds_are_independently_editable_boolean_settings() {
    let directory = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let path = directory.path().join("tavluk.toml");
    let original = "[notifications]\nenabled = false # muted\n";
    fs::write(&path, original).unwrap();
    let ai = Service::new(directory.path());
    let mut watcher = Watcher::new(directory.path());
    let form = watcher.form(&ai);
    for key in KEYS {
        assert_eq!(form.defaults[key], false);
        assert_eq!(form.values[key], false);
    }

    let edit = |value: Value| -> Change {
        serde_json::from_value(json!({
            "values": { (KEYS[0]): value },
            "stamps": { (KEYS[0]): form.stamps[KEYS[0]] },
        }))
        .unwrap()
    };
    let rejected = watcher.save(&ai, &edit(json!("yes"))).unwrap();
    assert_eq!(rejected.invalid, [KEYS[0]]);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    let result = watcher.save(&ai, &edit(json!(true))).unwrap();
    assert!(result.invalid.is_empty() && result.changed.is_empty());
    let settings = result.saved.unwrap();
    assert!(!settings.enabled);
    assert!(settings.sounds.question);
    assert_eq!(result.form.values[KEYS[0]], true);
    for key in &KEYS[1..] {
        assert_eq!(result.form.values[key], false);
    }
    assert!(fs::read_to_string(path).unwrap().contains(original));
}
