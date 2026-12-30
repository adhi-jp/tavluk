#[path = "fixtures/strings.rs"]
mod test_data;

static STRINGS: test_data::Strings =
    test_data::Strings::new(include_str!("fixtures/settings.json"));

use serde_json::json;
use std::fs;
use tavluk_lib::{
    language::Locale,
    messages::Setting,
    settings::{Diagnostic, KeySource, Watcher, parse, template},
};

fn japanese(diagnostic: &Diagnostic) -> String {
    diagnostic.message(Locale::Ja)
}

#[test]
fn only_the_ai_address_and_whether_to_enter_a_key_reach_the_page() {
    for text in ["", "[notifications]\nenabled = false", &template()] {
        let settings = parse(text);
        assert!(settings.errors.is_empty() && settings.ai.is_none());
        assert!(serde_json::to_value(settings).unwrap()["ai"].is_null());
    }
    for skip in ["api_key_env", "api_key_command"] {
        let example = template()
            .lines()
            .filter(|line| !line.contains(skip))
            .collect::<Vec<_>>()
            .join("\n")
            .replace("\n# ", "\n");
        let example = parse(&example);
        assert!(example.errors.is_empty());
        let ai = example.ai.as_ref().unwrap();
        assert_eq!(ai.url, "http://127.0.0.1:11434/v1");
        assert_eq!(ai.timeout, 10);
        assert!(!ai.options.is_empty());
        assert_eq!(
            matches!(&ai.key, KeySource::Command(_)),
            skip == "api_key_env"
        );
        let page = serde_json::to_value(&example).unwrap();
        assert_eq!(page["ai"], json!({"url": ai.url, "entered": false}));
        for hidden in ["TAVLUK_AI_KEY", "op://", "qwen3", "reasoning_effort"] {
            assert!(!page.to_string().contains(hidden));
        }
    }

    let settings = parse(
        r#"[notifications.ai]
url = "https://example.invalid/v1/"
model = "my-model"
timeout = 120
options = { custom = { limit = 20 } }
key = "not-a-key"
"#,
    );
    assert_eq!(settings.errors.len(), 1);
    assert!(japanese(&settings.errors[0]).contains("notifications.ai.key"));
    let ai = settings.ai.as_ref().unwrap();
    assert_eq!(ai.timeout, 120);
    assert_eq!(ai.options["custom"]["limit"].as_integer(), Some(20));
    let page = serde_json::to_value(settings).unwrap();
    assert_eq!(
        page["ai"],
        json!({"url":"https://example.invalid/v1", "entered":true})
    );
    for hidden in ["my-model", "custom", "not-a-key"] {
        assert!(!page.to_string().contains(hidden));
    }
    let text = "[notifications.ai]\nmodel = 'my-model' ?";
    let broken = parse(text);
    let reason = text.parse::<toml::Table>().unwrap_err();
    assert!(japanese(&broken.errors[0]).contains(&format!(
        include_str!("fixtures/settings/parse_error_line.txt"),
        reason.message()
    )));
    let page = serde_json::to_value(&broken).unwrap();
    let diagnostic = &page["errors"][0];
    assert!(diagnostic["en"].as_str().unwrap().contains(&format!(
        "{} ({})",
        STRINGS.get("syntax_line_en"),
        reason.message()
    )));
    assert!(
        diagnostic["ja"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("defaults_fragment"))
    );
    assert!(
        diagnostic["en"]
            .as_str()
            .unwrap()
            .contains(STRINGS.get("defaults_fragment_en"))
    );
    assert!(!page.to_string().contains("my-model"));
}

#[test]
fn invalid_fields_serialize_as_a_pair_of_localized_warnings() {
    let settings = parse("[terminal]\nfont_size = 2\n");
    let page = serde_json::to_value(&settings).unwrap();
    assert_eq!(
        page["errors"],
        json!([{
            "en": STRINGS.get("invalid_font_size_en"),
            "ja": STRINGS.get("invalid_font_size_ja"),
        }])
    );
}

#[test]
fn an_invalid_or_ambiguous_key_source_disables_ai_without_showing_values() {
    let read = |fields: &str| {
        parse(&format!(
            "[notifications.ai]\nurl = 'http://localhost'\nmodel = 'm'\n{fields}"
        ))
    };
    for (name, values) in [
        (
            "api_key_env",
            &["false", "''", "'hidden=x'", r#""hidden\n""#][..],
        ),
        (
            "api_key_command",
            &[
                "'hidden'",
                "[]",
                "['', 'hidden']",
                "['hidden', 1]",
                r#"["hidden", "a\u0000b"]"#,
            ][..],
        ),
    ] {
        for value in values {
            let s = read(&format!("{name} = {value}"));
            assert!(s.ai.is_none());
            assert_eq!(s.errors.len(), 1);
            assert!(japanese(&s.errors[0]).contains(&format!("notifications.ai.{name}")));
            assert!(!japanese(&s.errors[0]).contains("hidden"));
            assert!(!serde_json::to_string(&s).unwrap().contains("hidden"));
        }
    }
    let both = read("api_key_command = ['hidden']\napi_key_env = 'hidden'");
    assert!(both.ai.is_none());
    assert_eq!(both.errors.len(), 1);
    assert!(japanese(&both.errors[0]).contains("notifications.ai.api_key_command"));
    assert!(!japanese(&both.errors[0]).contains("hidden"));
    assert!(!serde_json::to_string(&both).unwrap().contains("hidden"));
    let s = read("api_key_command = ['node.exe', 'arg', '']");
    assert!(s.errors.is_empty());
    assert!(
        matches!(s.ai.unwrap().key, KeySource::Command(args) if args == ["node.exe", "arg", ""])
    );
}

#[test]
fn ai_requires_a_base_url_and_model_and_reports_each_bad_field() {
    let read = |fields: &str| parse(&format!("[notifications.ai]\n{fields}"));
    for url in [
        "http://localhost:80",
        "https://example.invalid/v1",
        "http://[::1]/v1/",
    ] {
        let settings = read(&format!("url = '{url}'\nmodel = 'm'"));
        assert!(settings.errors.is_empty());
        assert_eq!(settings.ai.unwrap().timeout, 10);
    }
    for url in [
        "",
        "http://",
        "https:///v1",
        "http:localhost",
        "ftp://host",
        "http://user:pw@host",
        "https://@host",
        "http://host?x",
        "http://host/v1#",
        "http://host path",
        "http://host:wrong",
    ] {
        let settings = read(&format!("url = '{url}'\nmodel = 'm'"));
        assert!(settings.ai.is_none(), "{url}");
        assert_eq!(settings.errors.len(), 1);
        assert!(japanese(&settings.errors[0]).contains("notifications.ai.url"));
    }
    for (fields, key) in [
        ("url = 'http://localhost'", "model"),
        ("model = 'm'", "url"),
        ("url = 'http://localhost'\nmodel = ' '", "model"),
    ] {
        let settings = read(fields);
        assert!(settings.ai.is_none());
        assert!(japanese(&settings.errors[0]).contains(&format!("notifications.ai.{key}")));
    }
    let wrong = read("url = 1\nmodel = false\ntimeout = '5'\noptions = []\nother = 1");
    assert!(wrong.ai.is_none());
    assert_eq!(wrong.errors.len(), 5);
    for key in ["url", "model", "timeout", "options", "other"] {
        assert!(
            wrong
                .errors
                .iter()
                .any(|e| japanese(e).contains(&format!("notifications.ai.{key}")))
        );
    }
    for timeout in [0, 1, 120, 121] {
        let settings = read(&format!(
            "url = 'http://localhost'\nmodel = 'm'\ntimeout = {timeout}"
        ));
        let valid = (1..=120).contains(&timeout);
        assert_eq!(settings.errors.is_empty(), valid);
        assert_eq!(
            settings.ai.unwrap().timeout,
            if valid { timeout } else { 10 }
        );
    }
}

#[test]
fn automatic_updates_default_to_on_and_accept_only_booleans() {
    assert!(template().contains("[update]\n# auto = true"));
    for text in ["", &template(), "[update]\nauto = true"] {
        let settings = parse(text);
        assert!(settings.auto_update && settings.errors.is_empty());
    }
    let off = parse("[update]\nauto = false");
    assert!(off.errors.is_empty());
    assert_eq!(serde_json::to_value(off).unwrap()["auto_update"], false);
    let wrong = parse("[update]\nauto = 'false'");
    assert!(wrong.auto_update);
    assert_eq!(wrong.errors.len(), 1);
    assert!(japanese(&wrong.errors[0]).contains("update.auto"));
}

#[test]
fn messages_default_to_off_and_only_the_service_gets_the_range() {
    assert!(template().contains("[agents]\n# messages = \"group\""));
    for text in ["", &template(), "[agents]\nmessages = 'off'"] {
        let s = parse(text);
        assert_eq!(s.messages, Setting::Off);
        assert!(s.errors.is_empty());
    }
    for (name, setting) in [("all", Setting::All), ("group", Setting::Group)] {
        let s = parse(&format!("[agents]\nmessages = '{name}'"));
        assert!(s.errors.is_empty());
        assert_eq!(s.messages, setting);
        assert!(serde_json::to_value(s).unwrap().get("messages").is_none());
    }
    for value in ["'ALL'", "'on'", "true", "1", "[]"] {
        let s = parse(&format!("[agents]\nmessages = {value}"));
        assert_eq!(s.messages, Setting::Off);
        assert_eq!(s.errors.len(), 1);
        assert!(japanese(&s.errors[0]).contains("agents.messages"));
    }
}

#[test]
fn agents_may_write_on_their_own_unless_switched_off() {
    assert!(template().contains("\n# auto_send = true"));
    for (text, expected) in [
        ("", true),
        ("[agents]\nauto_send = true", true),
        ("[agents]\nauto_send = false", false),
    ] {
        let s = parse(text);
        assert!(s.errors.is_empty());
        assert_eq!(s.auto_send, expected);
        assert!(serde_json::to_value(s).unwrap().get("auto_send").is_none());
    }
    let s = parse("[agents]\nauto_send = 'false'");
    assert_eq!(s.errors.len(), 1);
    assert!(japanese(&s.errors[0]).contains("agents.auto_send"));
}

#[test]
fn early_messages_default_to_off_and_accept_only_booleans() {
    assert!(template().contains("\n# early_messages = false"));
    assert!(!parse("").early_messages);
    assert!(!parse(&template()).early_messages);
    for value in [false, true] {
        let s = parse(&format!("[agents]\nearly_messages = {value}"));
        assert!(s.errors.is_empty());
        assert_eq!(s.early_messages, value);
        assert!(
            serde_json::to_value(s)
                .unwrap()
                .get("early_messages")
                .is_none()
        );
    }
    let s = parse("[agents]\nearly_messages = 'true'");
    assert!(!s.early_messages);
    assert_eq!(s.errors.len(), 1);
    assert!(japanese(&s.errors[0]).contains("agents.early_messages"));
}

#[test]
fn agent_scroll_speeds_accept_only_supported_toml_integers() {
    type Speed = fn(&tavluk_lib::settings::Settings) -> u8;
    let fields: [(&str, Speed); 2] = [
        ("claude_scroll_speed", |s| s.claude_scroll_speed),
        ("codex_scroll_speed", |s| s.codex_scroll_speed),
    ];
    for (key, value) in fields {
        assert!(template().contains(&format!("\n# {key} = 0")));
        assert_eq!(value(&parse("")), 0);
        for speed in [0, 2, 3, 5] {
            let settings = parse(&format!("[agents]\n{key} = {speed}"));
            assert!(settings.errors.is_empty());
            assert_eq!(value(&settings), speed);
            assert!(serde_json::to_value(settings).unwrap().get(key).is_none());
        }
        for speed in ["-1", "1", "4", "3.0", "'3'", "true", "256"] {
            let settings = parse(&format!("[agents]\n{key} = {speed}"));
            assert_eq!(value(&settings), 0);
            assert_eq!(settings.errors.len(), 1);
            assert!(japanese(&settings.errors[0]).contains(key));
        }
    }
}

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
    assert!(japanese(&s.errors[0]).contains("notifications.agent_text"));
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
        [app]
        font_families = []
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
    assert_eq!(
        s.terminal.font_families[4],
        STRINGS.get("default_terminal_emoji_font")
    );
    assert!(s.enabled);
    assert_eq!(s.app.font_families[0], STRINGS.get("default_app_font"));
    assert_eq!(s.errors.len(), 9);
    for name in [
        "terminal.scrollback",
        "terminal.line_height",
        "terminal.font_families",
        "terminal.size",
        "app.font_families",
        "new_tab.shell",
        "new_tab.directory",
        "notifications.enabled",
        "other",
    ] {
        assert!(
            s.errors.iter().any(|e| japanese(e).contains(name)),
            "{name}"
        );
    }
    assert!(!parse("[terminal\n").errors.is_empty());
}

#[test]
fn the_page_and_the_terminal_have_fonts_of_their_own() {
    let default = parse("");
    let app = parse("[app]\nfont_families = [' One, Two ', 'serif']");
    assert_eq!(app.app.font_families, ["One, Two", "serif"]);
    assert_eq!(app.terminal.font_families, default.terminal.font_families);
    let terminal = parse("[terminal]\nfont_families = ['Consolas']");
    assert_eq!(terminal.terminal.font_families, ["Consolas"]);
    assert_eq!(terminal.app.font_families, default.app.font_families);
    for text in ["[]", "['a', '']", "['a', 1]", "'a'", "[\"a\\n\"]"] {
        let s = parse(&format!("[app]\nfont_families = {text}"));
        assert_eq!(s.errors.len(), 1, "{text}");
        assert_eq!(s.app.font_families, default.app.font_families);
    }
    // The example in the file stands for the default.
    let example = template().replace("# font_families", "font_families");
    let example = parse(&example);
    assert!(example.errors.is_empty());
    assert_eq!(example.app.font_families, default.app.font_families);
    assert_eq!(
        example.terminal.font_families,
        default.terminal.font_families
    );
}

#[test]
fn keys_are_texts_or_lists_of_texts_and_reach_the_page_as_written() {
    assert!(template().contains("\n[keys]\n# new_tab = \"Ctrl+Shift+T\"   # "));
    assert!(parse(&template()).keys.is_empty());
    let settings = parse(
        r#"[keys]
new_tab = "Ctrl+T"
search = ""
copy = ["F8", "nonsense"]
paste = []
unknown = "x"
"#,
    );
    assert!(settings.errors.is_empty());
    assert_eq!(
        serde_json::to_value(settings).unwrap()["keys"],
        json!({"new_tab": ["Ctrl+T"], "search": [], "copy": ["F8", "nonsense"], "paste": [], "unknown": ["x"]})
    );
    for value in ["1", "true", "['F8', '']", "['F8', 1]", "{ a = 'F8' }"] {
        let settings = parse(&format!("[keys]\nnew_tab = {value}\ncopy = 'F8'"));
        assert_eq!(settings.errors.len(), 1, "{value}");
        assert!(japanese(&settings.errors[0]).contains(" keys.new_tab "));
        assert_eq!(settings.keys.len(), 1);
    }
    let settings = parse("keys = 1");
    assert!(settings.keys.is_empty() && japanese(&settings.errors[0]).contains(" keys "));
}

#[test]
fn creation_is_exclusive_and_live_reload_leaves_user_text_intact() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let mut watcher = Watcher::new(tmp.path());
    assert_eq!(fs::read_to_string(&watcher.path).unwrap(), template());
    assert!(watcher.settings().errors.is_empty());
    assert!(watcher.refresh().unwrap().is_none());
    let text = include_str!("fixtures/settings/user_settings.toml");
    fs::write(&watcher.path, text).unwrap();
    let s = watcher.refresh().unwrap().unwrap();
    assert!(s.errors.is_empty());
    assert_eq!(s.new_tab.shell, "wsl:Ubuntu");
    assert_eq!(s.new_tab.directory, "/home");
    assert_eq!(
        s.terminal.font_families[0],
        STRINGS.get("user_supplied_font_name")
    );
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
    assert!(!settings.auto_update);
    assert!(
        settings
            .errors
            .iter()
            .any(|e| japanese(e).contains("tavluk.toml"))
    );
    let page = serde_json::to_value(&settings).unwrap();
    for (language, wording) in [("en", "backup_warning_en"), ("ja", "backup_warning_ja")] {
        assert!(
            page["errors"][0][language]
                .as_str()
                .unwrap()
                .contains(STRINGS.get(wording))
        );
    }
    assert_eq!(fs::read_to_string(&watcher.path).unwrap(), template());
    assert!(watcher.refresh().unwrap().is_none());
    assert_eq!(watcher.settings().errors, settings.errors);
    fs::write(&watcher.path, "[terminal]\nfont_size = 16").unwrap();
    assert!(watcher.refresh().unwrap().unwrap().errors.is_empty());
    let backups: Vec<_> = fs::read_dir(tmp.path())
        .unwrap()
        .map(|item| item.unwrap().path())
        .filter(|path| path.extension().unwrap() == "broken")
        .collect();
    assert_eq!(backups.len(), 1);
    assert_eq!(fs::read(&backups[0]).unwrap(), [255, 254]);
}

#[test]
fn a_file_creation_failure_serializes_in_both_languages() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let file = tmp.path().join("existing");
    fs::write(&file, b"data").unwrap();
    let settings = Watcher::new(&file).settings();
    assert!(!settings.auto_update);
    assert_eq!(settings.errors.len(), 1);
    let page = serde_json::to_value(&settings.errors[0]).unwrap();
    for (language, wording) in [("en", "create_warning_en"), ("ja", "create_warning_ja")] {
        assert!(
            page[language]
                .as_str()
                .unwrap()
                .starts_with(STRINGS.get(wording))
        );
    }
    assert_eq!(fs::read(&file).unwrap(), b"data");
}

#[test]
fn a_polling_read_failure_serializes_in_both_languages_and_preserves_live_settings() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let path = tmp.path().join("tavluk.toml");
    fs::write(&path, "[terminal]\nfont_size = 20\n").unwrap();
    let mut watcher = Watcher::new(tmp.path());
    fs::remove_file(&path).unwrap();
    let error = watcher.refresh().unwrap_err();
    let payload = serde_json::to_value(error).unwrap();
    for (language, wording) in [("en", "read_warning_en"), ("ja", "read_warning_ja")] {
        assert!(
            payload[language]
                .as_str()
                .unwrap()
                .starts_with(STRINGS.get(wording))
        );
    }
    assert_eq!(watcher.settings().terminal.font_size, 20);
    fs::write(&path, "[terminal]\nfont_size = 9\n").unwrap();
    assert_eq!(watcher.refresh().unwrap().unwrap().terminal.font_size, 9);
}

#[test]
fn truncating_settings_during_a_save_does_not_resume_updates() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let path = tmp.path().join("tavluk.toml");
    fs::write(&path, "[update]\nauto = false").unwrap();
    let mut watcher = Watcher::new(tmp.path());
    fs::write(&path, "").unwrap();
    assert!(watcher.refresh().unwrap().is_none());
    assert!(!watcher.settings().auto_update);
    assert!(!Watcher::new(tmp.path()).settings().auto_update);
    fs::write(&path, "[update]\nauto = true").unwrap();
    assert!(watcher.refresh().unwrap().unwrap().auto_update);
}

fn stable_file(path: &std::path::Path, text: &str) {
    use std::time::{Duration, SystemTime};
    fs::write(path, text).unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(2))
        .unwrap();
}

#[test]
fn a_partial_save_can_look_like_a_valid_reset_to_defaults() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let path = tmp.path().join("tavluk.toml");
    let prefix = "[terminal]\nfont_size = 19\n";
    let complete = "[update]\nauto = false\n[agents]\nmessages = 'group'\nauto_send = false\nearly_messages = true\nsettings = true\nreplies = true\ncodex_questions = true";
    fs::write(&path, complete).unwrap();
    let mut watcher = Watcher::new(tmp.path());
    fs::write(&path, prefix).unwrap();
    let pending = watcher.refresh().unwrap().unwrap();
    assert_eq!(pending.terminal.font_size, 19);
    assert!(!pending.auto_update && !pending.auto_send);
    assert!(pending.early_messages);
    assert!(pending.agent_settings && pending.agent_replies && pending.codex_questions);
    assert_eq!(pending.messages, Setting::Group);

    fs::write(&path, format!("{prefix}{complete}")).unwrap();
    watcher.refresh().unwrap();
    assert!(!watcher.settings().auto_update);
    assert_eq!(watcher.settings().messages, Setting::Group);

    fs::write(&path, "[agents]\nmessages = 'off'").unwrap();
    let off = watcher.refresh().unwrap().unwrap();
    assert_eq!(off.messages, Setting::Off);
    assert!(!off.auto_update);

    // A deliberate removal must take effect without another write.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let settings = watcher.refresh().unwrap().unwrap();
    assert!(settings.auto_update && settings.auto_send);
    assert!(!settings.early_messages);
    assert!(!settings.agent_settings && !settings.agent_replies && !settings.codex_questions);
    assert_eq!(settings.messages, Setting::Off);
    assert!(watcher.refresh().unwrap().is_none());
}

#[test]
fn syntax_errors_keep_live_settings_but_use_defaults_at_startup() {
    let tmp = tempfile::tempdir_in("target").unwrap();
    let path = tmp.path().join("tavluk.toml");
    fs::write(&path, "[terminal").unwrap();
    let mut watcher = Watcher::new(tmp.path());
    let initial = watcher.settings();
    assert!(!initial.auto_update);
    assert_eq!(initial.terminal.scrollback, 1000);
    assert!(japanese(&initial.errors[0]).contains(STRINGS.get("defaults_fragment")));
    stable_file(
        &path,
        "[terminal]\nscrollback = 5000\n[notifications]\nenabled = false\n[agents]\nmessages = 'group'",
    );
    assert!(watcher.refresh().unwrap().unwrap().errors.is_empty());
    for text in ["[terminal]\nscrollback =", "["] {
        fs::write(&path, text).unwrap();
        let s = watcher.refresh().unwrap().unwrap();
        assert!(s.auto_update);
        assert_eq!(s.terminal.scrollback, 5000);
        assert_eq!(s.messages, Setting::Group);
        assert!(!s.enabled);
        assert_eq!(s.errors.len(), 1);
        assert!(japanese(&s.errors[0]).contains(STRINGS.get("retain_settings_fragment")));
        assert!(
            s.errors[0]
                .message(Locale::En)
                .contains(STRINGS.get("retain_settings_fragment_en"))
        );
    }
    stable_file(&path, "[terminal]\nscrollback = 1");
    let s = watcher.refresh().unwrap().unwrap();
    assert_eq!(s.terminal.scrollback, 1);
    assert_eq!(s.messages, Setting::Off);
    assert!(s.enabled && s.errors.is_empty());
    fs::write(&path, "[update]\nauto = false").unwrap();
    assert!(!watcher.refresh().unwrap().unwrap().auto_update);
    fs::write(&path, "[update").unwrap();
    assert!(!watcher.refresh().unwrap().unwrap().auto_update);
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
    for (shell, directory) in [
        ("wsl", "~/dev/app"),
        ("powershell", "~/dev/app"),
        ("powershell", r"~\dev\app"),
    ] {
        let s = parse(&format!(
            "[new_tab]\nshell = '{shell}'\ndirectory = '{directory}'"
        ));
        assert!(s.errors.is_empty());
        assert_eq!(s.new_tab.directory, directory);
    }
    for (shell, directory) in [
        ("powershell", "relative"),
        ("powershell", "~user/app"),
        ("wsl", "./dev"),
        ("wsl", r"~\dev"),
    ] {
        let s = parse(&format!(
            "[new_tab]\nshell = '{shell}'\ndirectory = '{directory}'"
        ));
        assert_eq!(s.new_tab.directory, "~");
        assert!(japanese(&s.errors[0]).contains("new_tab.directory"));
    }
}

#[test]
fn profiles_follow_the_built_in_ones_and_can_replace_them() {
    let profiles = |text: &str| {
        let settings = parse(text);
        assert!(settings.errors.is_empty(), "{:?}", settings.errors);
        serde_json::to_value(settings).unwrap()["profiles"].take()
    };
    let claude = json!({"name": STRINGS.get("claude_default_profile_name"), "command": "claude"});
    let codex = json!({"name": STRINGS.get("codex_default_profile_name"), "command": "codex"});
    for text in ["", &template(), "profiles = []"] {
        assert_eq!(profiles(text), json!([claude, codex]));
    }
    let list = profiles(include_str!("fixtures/settings/profile_settings.toml"));
    assert_eq!(
        list,
        json!([
            claude,
            {"name": STRINGS.get("user_codex_profile_name"), "command": "codex resume", "shell": "wsl"},
            {"name": STRINGS.get("user_web_profile_name"), "shell": "wsl:Ubuntu", "directory": "/home/u/web"},
            {"name": STRINGS.get("user_logs_profile_name")},
            {"name": STRINGS.get("user_tools_profile_name"), "shell": "powershell", "directory": r"C:\Tools"},
        ])
    );
    let example = template()
        .lines()
        .filter(|line| !line.contains("api_key_env"))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("\n# ", "\n");
    assert_eq!(profiles(&example)[2]["shell"], "wsl:Ubuntu");
}

#[test]
fn invalid_artwork_never_disables_a_profile() {
    let settings = parse(
        "profiles = [{ name = 'A', command = 'x', icon = 42 }, { name = 'B', icon = 'rgba:?' }]",
    );
    assert!(settings.errors.is_empty());
    let profiles = &settings.profiles[2..];
    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0].command.as_deref(), Some("x"));
    assert_eq!(profiles[0].icon, None);
    assert_eq!(profiles[1].icon.as_deref(), Some("rgba:?"));
}

#[test]
fn a_faulty_profile_is_skipped_and_named_and_the_rest_stays() {
    let check = |profiles: &str, key: &str, names: &[&str]| {
        let settings = parse(&format!("{profiles}\n[terminal]\nfont_size = 19"));
        assert_eq!(
            settings.errors.len(),
            1,
            "{profiles}: {:?}",
            settings.errors
        );
        assert!(
            japanese(&settings.errors[0]).contains(&format!(" {key} ")),
            "{profiles}: {:?}",
            settings.errors
        );
        assert_eq!(settings.terminal.font_size, 19);
        let found: Vec<_> = settings.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(found, names);
    };
    for (fields, field) in [
        ("command = 'x'", "name"),
        ("name = 1", "name"),
        ("name = ' '", "name"),
        (r#"name = "a\tb""#, "name"),
        ("name = 'A'\ncommand = 1", "command"),
        ("name = 'A'\ncommand = \"a\\nb\"", "command"),
        ("name = 'A'\nshell = 'cmd'", "shell"),
        ("name = 'A'\nshell = 1", "shell"),
        ("name = 'A'\nshell = 'cmd'\ndirectory = '/home'", "shell"),
        ("name = 'A'\ndirectory = 3", "directory"),
        ("name = 'A'\ndirectory = ''", "directory"),
        ("name = 'A'\ndirectory = '/home'", "directory"),
        ("name = 'A'\nshell = 'wsl'\ndirectory = 'C:\\'", "directory"),
        (
            "name = 'A'\nshell = 'powershell'\ndirectory = 'x'",
            "directory",
        ),
        ("name = 'A'\ndir = '~'", "dir"),
    ] {
        check(
            &format!(
                "[[profiles]]\nname = 'Good'\n[[profiles]]\n{fields}\n[[profiles]]\nname = 'Last'"
            ),
            &format!("profiles[2].{field}"),
            &[
                STRINGS.get("claude_default_profile_name"),
                STRINGS.get("codex_default_profile_name"),
                STRINGS.get("enabled_user_profile_name"),
                STRINGS.get("final_user_profile_name"),
            ],
        );
    }
    let built_in = [
        STRINGS.get("claude_default_profile_name"),
        STRINGS.get("codex_default_profile_name"),
    ];
    check("profiles = ['x']", "profiles[1]", &built_in);
    check("profiles = 1", "profiles", &built_in);
    check("[profiles]\nname = 'x'", "profiles", &built_in);
}
