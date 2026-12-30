#[path = "fixtures/strings.rs"]
mod test_data;

static STRINGS: test_data::Strings =
    test_data::Strings::new(include_str!("fixtures/settings_edit.json"));

use serde_json::{Value, json};
use std::{
    fs,
    os::windows::fs::{OpenOptionsExt, symlink_file},
    path::PathBuf,
    process::Command,
    time::{Duration, SystemTime},
};
use tavluk_lib::{
    ai::Service,
    language::Locale,
    messages::Setting,
    settings::{Watcher, template},
    settings_edit::{Form, Outcome},
};
use tempfile::TempDir;

struct Screen {
    dir: TempDir,
    watcher: Watcher,
    ai: Service,
    path: PathBuf,
}

impl Screen {
    fn new(text: &str) -> Self {
        Self::below(env!("CARGO_TARGET_TMPDIR"), text)
    }

    fn below(folder: &str, text: &str) -> Self {
        let dir = tempfile::tempdir_in(folder).unwrap();
        let path = dir.path().join("tavluk.toml");
        fs::write(&path, text).unwrap();
        Self {
            watcher: Watcher::new(dir.path()),
            ai: Service::new(dir.path()),
            path,
            dir,
        }
    }

    fn form(&self) -> Form {
        self.watcher.form(&self.ai)
    }

    fn send(&mut self, change: Value) -> Result<Outcome, String> {
        let change = serde_json::from_value(change).unwrap();
        self.watcher.save(&self.ai, &change)
    }

    /// Saves with the stamps of the present file.
    fn try_save(&mut self, mut change: Value) -> Result<Outcome, String> {
        change["stamps"] = json!(self.form().stamps);
        self.send(change)
    }

    fn save(&mut self, change: Value) -> Outcome {
        let outcome = self.try_save(change).unwrap();
        assert!(outcome.changed.is_empty(), "{:?}", outcome.changed);
        assert!(outcome.invalid.is_empty(), "{:?}", outcome.invalid);
        assert_eq!(files(&self.dir), 1 + usize::from(outcome.form.has_key));
        outcome
    }

    fn values(&mut self, values: Value) -> Outcome {
        self.save(json!({ "values": values }))
    }

    fn profiles(&mut self, list: Value) -> Outcome {
        self.save(json!({ "profiles": list }))
    }

    fn text(&self) -> String {
        fs::read_to_string(&self.path).unwrap()
    }
}

fn files(dir: &TempDir) -> usize {
    fs::read_dir(dir.path()).unwrap().count()
}

#[track_caller]
fn changes(before: &str, values: Value, after: &str) {
    let mut screen = Screen::new(before);
    screen.values(values);
    assert_eq!(screen.text(), after);
}

#[track_caller]
fn lists(before: &str, list: Value, after: &str) {
    let mut screen = Screen::new(before);
    screen.profiles(list);
    assert_eq!(screen.text(), after);
}

fn below(text: &str, header: &str, lines: &str) -> String {
    let header = format!("\n{header}\n");
    assert_eq!(text.matches(&header).count(), 1);
    text.replace(&header, &format!("{header}{lines}"))
}

#[test]
fn each_setting_goes_into_its_section_of_the_untouched_template() {
    for (key, value, header, line) in [
        (
            "app.font_families",
            json!(["A B", "serif"]),
            "[app]",
            "font_families = [\"A B\", \"serif\"]\n",
        ),
        (
            "terminal.scrollback",
            json!(5000),
            "[terminal]",
            "scrollback = 5000\n",
        ),
        (
            "terminal.font_size",
            json!(18),
            "[terminal]",
            "font_size = 18\n",
        ),
        (
            "terminal.line_height",
            json!(1.2),
            "[terminal]",
            "line_height = 1.2\n",
        ),
        (
            "terminal.line_height",
            json!(2),
            "[terminal]",
            "line_height = 2.0\n",
        ),
        (
            "terminal.font_families",
            json!(["Consolas"]),
            "[terminal]",
            "font_families = [\"Consolas\"]\n",
        ),
        (
            "new_tab.shell",
            json!("wsl:Ubuntu"),
            "[new_tab]",
            "shell = \"wsl:Ubuntu\"\n",
        ),
        (
            "new_tab.directory",
            json!("~/dev"),
            "[new_tab]",
            "directory = \"~/dev\"\n",
        ),
        (
            "keys.new_tab",
            json!(["Ctrl+T"]),
            "[keys]",
            "new_tab = \"Ctrl+T\"\n",
        ),
        ("keys.search", json!([]), "[keys]", "search = \"\"\n"),
        (
            "keys.tab_1",
            json!(["F1", "F2"]),
            "[keys]",
            "tab_1 = [\"F1\", \"F2\"]\n",
        ),
        ("update.auto", json!(false), "[update]", "auto = false\n"),
        (
            "agents.messages",
            json!("all"),
            "[agents]",
            "messages = \"all\"\n",
        ),
        (
            "agents.auto_send",
            json!(false),
            "[agents]",
            "auto_send = false\n",
        ),
        (
            "notifications.enabled",
            json!(false),
            "[notifications]",
            "enabled = false\n",
        ),
        (
            "notifications.agent_text",
            json!(false),
            "[notifications]",
            "agent_text = false\n",
        ),
    ] {
        changes(
            &template(),
            json!({ key: value }),
            &below(&template(), header, line),
        );
    }
    // The commented examples at the end stay in the section where they are.
    changes(
        &template(),
        json!({"notifications.ai.timeout": 20}),
        &format!("{}\n[notifications.ai]\ntimeout = 20\n", template()),
    );
    changes(
        &template(),
        json!({"notifications.ai.url": "http://localhost/v1", "notifications.ai.model": "m"}),
        &format!(
            "{}\n[notifications.ai]\nurl = \"http://localhost/v1\"\nmodel = \"m\"\n",
            template()
        ),
    );
}

#[test]
fn agent_scroll_speeds_round_trip_as_integers_and_are_not_agent_fields() {
    use tavluk_lib::settings_edit::agent::Field;

    let keys = ["agents.claude_scroll_speed", "agents.codex_scroll_speed"];
    let mut screen = Screen::new(&template());
    for key in keys {
        let form = screen.form();
        assert_eq!(form.defaults[key], 0);
        assert_eq!(form.values[key], 0);
        assert!(!form.set.contains(&key));
        assert!(Field::parse(key).is_err());
    }
    for (claude, codex) in [(2, 5), (3, 2), (5, 3), (0, 0)] {
        let values = json!({(keys[0]): claude, (keys[1]): codex});
        let form = screen.values(values).form;
        let table: toml::Table = screen.text().parse().unwrap();
        for (key, value) in keys.into_iter().zip([claude, codex]) {
            assert_eq!(form.values[key], value);
            assert!(form.set.contains(&key));
            assert_eq!(
                table["agents"][key.strip_prefix("agents.").unwrap()].as_integer(),
                Some(value)
            );
        }
    }
    let saved = screen.text();
    for key in keys {
        for value in [
            json!(-1),
            json!(1),
            json!(4),
            json!(3.0),
            json!("3"),
            json!(true),
        ] {
            let change = json!({"values": {(key): value}});
            let outcome = screen.try_save(change).unwrap();
            assert_eq!(outcome.invalid, [key]);
            assert!(outcome.saved.is_none());
            assert_eq!(screen.text(), saved);
        }
    }
    let reset = screen.values(json!({(keys[0]): null, (keys[1]): null}));
    for key in keys {
        assert_eq!(reset.form.values[key], 0);
        assert!(!reset.form.set.contains(&key));
    }
}

#[test]
fn an_invalid_extension_list_cannot_be_replaced_from_an_empty_form() {
    let original = "[links]\nextensions = [['md', 'none'], ['rs', 'bad']]\n";
    let mut screen = Screen::new(original);
    assert_eq!(screen.form().invalid, ["links.extensions"]);
    for value in [json!([["txt", "windows"]]), json!(null)] {
        let outcome = screen
            .try_save(json!({"values": {"links.extensions": value}}))
            .unwrap();
        assert_eq!(outcome.invalid, ["links.extensions"]);
        assert_eq!(screen.text(), original);
    }
    screen.values(json!({"links.codex_paths": true}));
    assert!(screen.text().contains("['md', 'none'], ['rs', 'bad']"));
}

#[test]
fn link_modes_commands_and_extensions_round_trip_only_through_the_settings_screen() {
    use tavluk_lib::settings_edit::agent::Field;
    let mut screen = Screen::new("[links]\nweb = 'windows' # keep\n");
    let form = screen.form();
    for (name, default) in [
        ("html", json!("tavluk")),
        ("markdown", json!("tavluk")),
        ("text", json!("tavluk")),
        ("image", json!("tavluk")),
        ("web", json!("windows")),
        ("commit", json!("tavluk")),
        ("extensions", json!([])),
        ("codex_paths", json!(false)),
    ] {
        let key = format!("links.{name}");
        assert_eq!(form.defaults[key.as_str()], default);
        assert_eq!(form.values[key.as_str()], default);
        assert!(Field::parse(&key).is_err());
    }
    let exe = r"C:\Program Files\Reader\reader.EXE";
    let rows = json!([["ts", exe, "--arg"], ["md", "windows"], ["mp3", "none"]]);
    let outcome = screen.values(json!({
        "links.web": [exe],
        "links.commit": [exe, "--show", "42 43"],
        "links.extensions": rows,
        "links.codex_paths": true
    }));
    let settings = outcome.saved.unwrap();
    assert!(settings.codex_link_paths);
    assert_eq!(settings.links["commit"], [exe, "--show", "42 43"]);
    assert_eq!(settings.link_extensions["ts"], [exe, "--arg"]);
    assert_eq!(settings.link_extensions["md"], ["windows"]);
    let form = screen.form();
    assert_eq!(form.values["links.web"], json!([exe]));
    assert_eq!(form.values["links.commit"], json!([exe, "--show", "42 43"]));
    assert_eq!(form.values["links.extensions"], rows);
    assert!(screen.text().contains("# keep"));

    let before = screen.text();
    for (key, value) in [
        ("links.commit", json!("windows")),
        ("links.html", json!([])),
        (
            "links.extensions",
            json!([["md", "none"], ["md", "windows"]]),
        ),
        ("links.extensions", json!([["md", 1]])),
        ("links.codex_paths", json!("true")),
    ] {
        let outcome = screen.try_save(json!({"values": {(key): value}})).unwrap();
        assert_eq!(outcome.invalid, [key]);
        assert!(outcome.saved.is_none());
        assert_eq!(screen.text(), before);
    }

    screen.values(json!({"links.extensions": []}));
    let conflict = screen
        .send(json!({
            "values": {"links.extensions": [["rs", "tavluk"]]},
            "stamps": form.stamps,
        }))
        .unwrap();
    assert_eq!(conflict.changed, ["links.extensions"]);
    assert!(conflict.saved.is_none());
}

#[test]
fn all_settings_go_into_the_template_at_once_and_out_of_it_again() {
    let mut screen = Screen::new(&template());
    let all = json!({
        "app.font_families": ["Meiryo"],
        "terminal.scrollback": 0,
        "terminal.font_size": 6,
        "terminal.line_height": 1.5,
        "terminal.font_families": ["Consolas"],
        "new_tab.shell": "powershell",
        "new_tab.directory": r"C:\work",
        "links.html": "windows",
        "links.markdown": "tavluk",
        "links.text": "none",
        "links.image": "windows",
        "links.web": "none",
        "links.commit": "tavluk",
        "links.extensions": [["md", "none"]],
        "links.codex_paths": true,
        "update.auto": false,
        "agents.messages": "group",
        "agents.auto_send": false,
        "agents.early_messages": true,
        "agents.claude_scroll_speed": 5,
        "agents.codex_scroll_speed": 3,
        "agents.settings": true,
        "agents.replies": true,
        "agents.codex_questions": true,
        "notifications.enabled": false,
        "notifications.agent_text": false,
        "notifications.sound_volume": 73,
        "notifications.sound_question": true,
        "notifications.sound_blocked": true,
        "notifications.sound_done": true,
        "notifications.sound_error": true,
        "notifications.sound_message": true,
        "notifications.ai.url": "https://example.invalid/v1",
        "notifications.ai.model": "qwen",
        "notifications.ai.timeout": 30,
    });
    let outcome = screen.values(all.clone());
    let mut expected = template();
    for (header, lines) in [
        ("[app]", "font_families = [\"Meiryo\"]\n"),
        (
            "[terminal]",
            "scrollback = 0\nfont_size = 6\nline_height = 1.5\nfont_families = [\"Consolas\"]\n",
        ),
        (
            "[new_tab]",
            "shell = \"powershell\"\ndirectory = 'C:\\work'\n",
        ),
        (
            "[links]",
            "html = \"windows\"\nmarkdown = \"tavluk\"\ntext = \"none\"\nimage = \"windows\"\nweb = \"none\"\ncommit = \"tavluk\"\nextensions = [[\"md\", \"none\"]]\ncodex_paths = true\n",
        ),
        ("[update]", "auto = false\n"),
        (
            "[agents]",
            "messages = \"group\"\nauto_send = false\nearly_messages = true\nclaude_scroll_speed = 5\ncodex_scroll_speed = 3\nsettings = true\nreplies = true\ncodex_questions = true\n",
        ),
        (
            "[notifications]",
            "enabled = false\nagent_text = false\nsound_volume = 73\nsound_question = true\nsound_blocked = true\nsound_done = true\nsound_error = true\nsound_message = true\n",
        ),
    ] {
        expected = below(&expected, header, lines);
    }
    let section = "\n[notifications.ai]\n";
    let ai = "url = \"https://example.invalid/v1\"\nmodel = \"qwen\"\ntimeout = 30\n";
    assert_eq!(screen.text(), format!("{expected}{section}{ai}"));
    assert_eq!(json!(outcome.form.values), all);
    assert_eq!(outcome.form.set.len(), 35);

    let mut nothing = all;
    nothing
        .as_object_mut()
        .unwrap()
        .values_mut()
        .for_each(|value| *value = Value::Null);
    let outcome = screen.values(nothing);
    assert_eq!(screen.text(), format!("{}{section}", template()));
    assert_eq!(outcome.form.values, outcome.form.defaults);
    assert!(outcome.form.set.is_empty());
}

const HAND: &str = include_str!("fixtures/settings_edit/settings_with_user_comments.toml");

#[test]
fn a_section_by_hand_keeps_its_comments_marks_and_line_ends() {
    let expected = HAND
        .replace("font_size = 15   #", "font_size = 18   #")
        .replace(
            STRINGS.get("original_unknown_setting"),
            STRINGS.get("updated_unknown_setting"),
        )
        .replace("'http://127.0.0.1:1/v1' #", "\"http://127.0.0.1:2/v1\" #")
        .replace("model = \"a\"", "model = \"b\"")
        .replace("[other]", "[update]\nauto = false\n\n[other]");
    let values = json!({
        "terminal.font_size": 18,
        "terminal.scrollback": 5,
        "notifications.ai.url": "http://127.0.0.1:2/v1",
        "notifications.ai.model": "b",
        "update.auto": false,
    });
    changes(HAND, values.clone(), &expected);
    let windows = |text: &str| text.replace('\n', "\r\n");
    changes(&windows(HAND), values.clone(), &windows(&expected));
    changes(
        &format!("\u{feff}{}", windows(HAND)),
        values.clone(),
        &format!("\u{feff}{}", windows(&expected)),
    );
    let mixed = HAND.replacen('\n', "\r\n", 3);
    changes(&mixed, values, &expected);
    changes(
        HAND,
        json!({"terminal.font_size": null, "notifications.ai.timeout": null}),
        &HAND
            .replace("font_size = 15   # points\n", "")
            .replace("timeout = 0\n", ""),
    );
    changes(
        "[terminal]",
        json!({"terminal.font_size": 9}),
        "[terminal]\nfont_size = 9\n",
    );
    changes(
        "[terminal]\nscrollback = 1",
        json!({"terminal.font_size": 9}),
        "[terminal]\nscrollback = 1\nfont_size = 9\n",
    );
    changes(
        "",
        json!({"terminal.font_size": 9}),
        "[terminal]\nfont_size = 9\n",
    );
    changes(
        "[terminal]\nfont_families = [\n  \"a\", # first\n  \"b\",\n] # both\n# next\n",
        json!({"terminal.font_size": 9, "terminal.font_families": ["c"]}),
        include_str!("fixtures/settings_edit/font_settings_with_comments.toml"),
    );
}

#[test]
fn dotted_keys_stay_dotted() {
    changes(
        include_str!("fixtures/settings_edit/before_dotted_edit.toml"),
        json!({
            "terminal.font_size": 18,
            "terminal.scrollback": 5,
            "notifications.ai.url": "http://localhost",
            "notifications.ai.model": "m",
        }),
        include_str!("fixtures/settings_edit/after_dotted_edit.toml"),
    );
    changes(
        "[notifications]\n  \"ai\" . url = \"http://a\" # x\n  ai.model = \"m\"\n# end\n",
        json!({"notifications.ai.timeout": 5, "notifications.ai.url": "http://b"}),
        "[notifications]\n  \"ai\" . url = \"http://b\" # x\n  ai.model = \"m\"\n  \"ai\" . timeout = 5\n# end\n",
    );
    changes(
        include_str!("fixtures/settings_edit/dotted_edit_without_section.toml"),
        json!({"terminal.font_size": null}),
        "update.auto = false\n",
    );
}

#[test]
fn inline_tables_stay_inline() {
    changes(
        include_str!("fixtures/settings_edit/before_inline_table_edit.toml"),
        json!({
            "notifications.ai.url": "http://b",
            "notifications.ai.model": "n",
            "notifications.ai.timeout": 5,
        }),
        include_str!("fixtures/settings_edit/after_inline_table_edit.toml"),
    );
    changes(
        "terminal = {}\nnotifications = {enabled = true}\nagents = { messages = \"all\" }\n",
        json!({
            "terminal.font_size": 18,
            "notifications.ai.timeout": 5,
            "agents.messages": null,
        }),
        "terminal = { font_size = 18 }\nnotifications = {enabled = true, ai = { timeout = 5 }}\nagents = { }\n",
    );
    changes(
        "notifications = { ai.url = \"http://a\", ai.model = \"m\", enabled = true }\n",
        json!({"notifications.ai.timeout": 5, "notifications.enabled": null}),
        "notifications = { ai.url = \"http://a\", ai.model = \"m\", ai.timeout = 5 }\n",
    );
    changes(
        include_str!("fixtures/settings_edit/before_inline_multiline_edit.toml"),
        json!({"terminal.line_height": 1.5, "terminal.font_size": null}),
        include_str!("fixtures/settings_edit/after_inline_multiline_edit.toml"),
    );
}

#[test]
fn a_new_section_stands_in_the_order_of_the_template_and_never_takes_over_comments() {
    changes(
        "[terminal]\n# font_size = 15\n[notifications]\n# enabled = true",
        json!({"keys.copy": ["F8"], "notifications.ai.timeout": 5, "agents.auto_send": false}),
        "[terminal]\n# font_size = 15\n\n[keys]\ncopy = \"F8\"\n\n[agents]\nauto_send = false\n\n\
         [notifications]\n# enabled = true\n\n[notifications.ai]\ntimeout = 5\n",
    );
    changes(
        "[notifications.ai]\ntimeout = 5\n\n# last\n",
        json!({"notifications.enabled": false}),
        "[notifications.ai]\ntimeout = 5\n\n# last\n\n[notifications]\nenabled = false\n",
    );
    // A line in a value is no comment, whatever it looks like.
    lists(
        "[terminal]\nx = \"\"\"\n# \"\"\"\n[[profiles]]\nname = \"A\"\n",
        json!([]),
        "[terminal]\nx = \"\"\"\n# \"\"\"\n",
    );
    changes(
        "[terminal]\nfont_size = 15\n\n# about\n[keys]\n",
        json!({"new_tab.shell": "wsl"}),
        "[terminal]\nfont_size = 15\n\n[new_tab]\nshell = \"wsl\"\n\n# about\n[keys]\n",
    );
}

#[test]
fn a_value_that_is_already_there_writes_nothing() {
    let text = "[terminal]\nline_height = 1\nfont_families = [ 'a' ]\n[new_tab]\ndirectory = '~'\n\
                [keys]\nsearch = [\"F3\"]\ncopy = []\r\n[[profiles]]\nname = 'A'\n";
    let mut screen = Screen::new(text);
    let old = SystemTime::now() - Duration::from_secs(60);
    let file = fs::File::options().write(true).open(&screen.path).unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    let before = fs::metadata(&screen.path).unwrap().modified().unwrap();
    let outcome = screen.save(json!({
        "values": {
            "terminal.line_height": 1.0,
            "terminal.font_families": ["a"],
            "terminal.font_size": null,
            "new_tab.directory": "~",
            "keys.search": ["F3"],
            "keys.copy": [],
        },
        "profiles": [{"from": 0, "name": "A"}],
    }));
    assert!(outcome.saved.is_none());
    assert_eq!(screen.text(), text);
    assert_eq!(
        fs::metadata(&screen.path).unwrap().modified().unwrap(),
        before
    );
}

#[test]
fn a_change_from_outside_stops_only_the_values_it_touched() {
    let start = "[terminal]\nfont_size = 15\n[new_tab]\nshell = 'wsl'\n[notifications.ai]\n\
                 url = 'http://a'\nmodel = 'm'\ntimeout = 5\n[keys]\ncopy = 'F8'\n[[profiles]]\nname = 'A'\n";
    for (from, to, group, change) in [
        (
            "= 15",
            "= 16",
            "terminal.font_size",
            json!({"values": {"terminal.font_size": 20}}),
        ),
        (
            "= 15",
            "= 15.0",
            "terminal.font_size",
            json!({"values": {"terminal.font_size": 20}}),
        ),
        (
            "font_size = 15\n",
            "",
            "terminal.font_size",
            json!({"values": {"terminal.font_size": null}}),
        ),
        (
            "'wsl'",
            "'pwsh'",
            "new_tab",
            json!({"values": {"new_tab.directory": "~/x"}}),
        ),
        (
            "http://a",
            "http://b",
            "notifications.ai",
            json!({"values": {"notifications.ai.model": "n"}}),
        ),
        (
            "'m'",
            "'n'",
            "notifications.ai",
            json!({"values": {"notifications.ai.url": "http://b"}}),
        ),
        (
            "= 5",
            "= 5\napi_key_env = 'K'",
            "notifications.ai",
            json!({"values": {"notifications.ai.url": "http://b"}}),
        ),
        (
            "= 5",
            "= 6",
            "notifications.ai.timeout",
            json!({"values": {"notifications.ai.timeout": 7}}),
        ),
        (
            "'F8'",
            "'F9'",
            "keys",
            json!({"values": {"keys.paste": ["F7"]}}),
        ),
        ("'A'", "'B'", "profiles", json!({"profiles": []})),
        (
            "'A'",
            "'A'\nicon = 'rgba:AA=='",
            "profiles",
            json!({"profiles": []}),
        ),
        (
            "name = 'A'",
            "name = 'A'\n[[profiles]]",
            "profiles",
            json!({"profiles": []}),
        ),
        (
            "http://a",
            "http://b",
            "notifications.ai",
            json!({"aiKey": "new"}),
        ),
    ] {
        let mut screen = Screen::new(start);
        let mut change = change;
        change["stamps"] = json!(screen.form().stamps);
        let outside = start.replace(from, to);
        assert_ne!(start, outside);
        fs::write(&screen.path, &outside).unwrap();
        let outcome = screen.send(change.clone()).unwrap();
        assert_eq!(outcome.changed, [group], "{to}");
        assert!(outcome.saved.is_none() && outcome.invalid.is_empty());
        assert!(!outcome.form.has_key);
        assert_eq!(screen.text(), outside);
        assert_eq!(json!(outcome.form), json!(screen.form()));

        // The answer has what the next attempt needs.
        change["stamps"] = json!(outcome.form.stamps);
        let outcome = screen.send(change.clone()).unwrap();
        assert!(outcome.changed.is_empty());
        change["stamps"] = json!({});
        assert_eq!(screen.send(change).unwrap().changed, [group]);
    }

    let mut screen = Screen::new(start);
    let stamps = screen.form().stamps;
    let outside = start
        .replace("font_size = 15", "font_size =  15 # new")
        .replace("'m'", "\"m\"")
        .replace("timeout = 5", "timeout = 6");
    fs::write(&screen.path, &outside).unwrap();
    let change = json!({
        "values": {"terminal.font_size": 20, "notifications.ai.model": "n"},
        "stamps": stamps,
    });
    assert!(screen.send(change).unwrap().changed.is_empty());
    let expected = outside
        .replace(" 15 # new", " 20 # new")
        .replace("\"m\"", "\"n\"");
    assert_eq!(screen.text(), expected);
}

#[test]
fn only_the_settings_of_the_screen_can_be_changed() {
    let mut screen = Screen::new(HAND);
    for key in [
        "notifications.ai.api_key_command",
        "notifications.ai.api_key_env",
        "notifications.ai.options",
        "notifications.ai",
        "notifications",
        "profiles",
        "terminal.size",
        "keys",
        "keys.",
        "keys.A",
        "keys.a.b",
        "keys.a-b",
        "",
    ] {
        for value in [json!(["calc.exe"]), Value::Null] {
            let error = screen
                .try_save(json!({"values": {key: value, "terminal.font_size": 20}}))
                .unwrap_err();
            assert!(error.contains(&format!("{key} ")), "{error}");
        }
    }
    assert_eq!(screen.text(), HAND);
}

#[test]
fn a_wrong_value_is_named_and_nothing_is_written() {
    let mut screen = Screen::new(HAND);
    for (key, value) in [
        ("app.font_families", json!([])),
        ("app.font_families", json!(["a", 1])),
        ("terminal.scrollback", json!(-1)),
        ("terminal.font_size", json!(12.5)),
        ("terminal.font_size", json!({"x": 1})),
        ("terminal.line_height", json!("1")),
        ("new_tab.shell", json!("cmd")),
        ("new_tab.directory", json!("relative")),
        ("agents.messages", json!("on")),
        ("agents.early_messages", json!("true")),
        ("notifications.enabled", json!("false")),
        ("notifications.ai.url", json!("http://user:secret@host")),
        ("notifications.ai.url", Value::Null),
        ("notifications.ai.model", json!(" ")),
        ("notifications.ai.timeout", json!(0)),
        ("keys.copy", json!("F8")),
        ("keys.copy", json!(["F8", ""])),
    ] {
        let outcome = screen
            .try_save(json!({"values": {key: value, "update.auto": false}, "aiKey": "k"}))
            .unwrap();
        assert_eq!(outcome.invalid, [key], "{value}");
        assert!(outcome.saved.is_none() && outcome.changed.is_empty());
        assert!(!outcome.form.has_key);
        assert!(!json!(outcome).to_string().contains("secret"));
        assert_eq!(screen.text(), HAND);
    }
    let outcome = screen
        .try_save(json!({"profiles": [{"name": "A"}, {"name": "", "shell": "cmd"}, {"name": "B", "directory": ""}]}))
        .unwrap();
    let named = [
        "profiles.1.name",
        "profiles.1.shell",
        "profiles.2.directory",
    ];
    assert_eq!(outcome.invalid, named);
    assert_eq!(screen.text(), HAND);

    // Half of the address and the model is not enough.
    let mut screen = Screen::new(&template());
    let outcome = screen
        .try_save(json!({"values": {"notifications.ai.url": "http://localhost"}}))
        .unwrap();
    assert_eq!(outcome.invalid, ["notifications.ai.model"]);
}

#[test]
fn a_name_that_has_to_be_a_section_is_not_overwritten() {
    for (text, values, name) in [
        (
            "terminal = 1\n",
            json!({"terminal.font_size": 9}),
            "terminal",
        ),
        ("[[keys]]\n", json!({"keys.copy": ["F8"]}), "keys"),
        (
            "[notifications]\nai = 'x'\n",
            json!({"notifications.ai.timeout": 9}),
            "notifications.ai",
        ),
        (
            "[terminal.font_size]\nx = 1\n",
            json!({"terminal.font_size": 9}),
            "terminal.font_size",
        ),
        (
            "terminal.font_size.x = 1\n",
            json!({"terminal.font_size": 9}),
            "terminal.font_size",
        ),
    ] {
        let mut screen = Screen::new(text);
        let error = screen.try_save(json!({ "values": values })).unwrap_err();
        assert!(error.contains(&format!(" {name} ")), "{error}");
        assert_eq!(screen.text(), text);
    }
    for text in ["profiles = 1\n", "[profiles]\nname = 'x'\n"] {
        let mut screen = Screen::new(text);
        let error = screen
            .try_save(json!({"profiles": [{"name": "A"}]}))
            .unwrap_err();
        assert!(error.contains(" profiles "), "{error}");
        assert_eq!(screen.text(), text);
    }
}

#[test]
fn a_broken_file_shows_the_defaults_and_is_left_alone() {
    let text = "[terminal]\nfont_size = 20\n[notifications.ai]\nurl = 'http://secret' ?\n";
    let mut screen = Screen::new(text);
    let form = screen.form();
    let error = form.error.clone().unwrap();
    assert!(error.contains(STRINGS.get("invalid_settings_line")) && !error.contains("secret"));
    assert_eq!(form.values, form.defaults);
    assert!(form.set.is_empty() && form.profiles.is_empty() && form.keys.is_empty());
    let refused = screen.try_save(json!({"values": {"terminal.font_size": 9}}));
    assert_eq!(refused.unwrap_err(), error);
    assert_eq!(screen.text(), text);
    let outcome = screen.try_save(json!({"aiKey": "k"})).unwrap();
    assert!(outcome.key_error.is_some() && !outcome.form.has_key);

    fs::write(&screen.path, [b'#', 0xff, b'\n']).unwrap();
    assert!(screen.form().error.unwrap().contains("tavluk.toml"));
    assert!(
        screen
            .try_save(json!({"values": {"terminal.font_size": 9}}))
            .is_err()
    );
    assert_eq!(fs::read(&screen.path).unwrap(), [b'#', 0xff, b'\n']);
}

#[test]
fn a_missing_file_counts_as_the_template() {
    let mut screen = Screen::new("[terminal]\nfont_size = 20\n");
    let old = screen.form().stamps;
    fs::remove_file(&screen.path).unwrap();
    let form = screen.form();
    assert!(form.error.is_none() && form.set.is_empty());
    let change = json!({"values": {"terminal.font_size": 9}, "stamps": old});
    assert_eq!(screen.send(change).unwrap().changed, ["terminal.font_size"]);
    assert!(!screen.path.exists());
    screen.values(json!({"terminal.font_size": 9}));
    assert_eq!(
        screen.text(),
        below(&template(), "[terminal]", "font_size = 9\n")
    );
}

#[test]
fn a_link_stays_a_link_and_its_file_is_changed() {
    let mut screen = Screen::new("");
    let elsewhere = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let real = elsewhere.path().join("dotfile.toml");
    fs::write(&real, "[terminal]\nfont_size = 15\n").unwrap();
    fs::remove_file(&screen.path).unwrap();
    if let Err(e) = symlink_file(&real, &screen.path) {
        println!(
            include_str!("fixtures/settings_edit/skipped_symbolic_link.txt"),
            error = e
        );
        return;
    }
    let outcome = screen.values(json!({"terminal.font_size": 18}));
    assert_eq!(outcome.saved.unwrap().terminal.font_size, 18);
    assert!(fs::symlink_metadata(&screen.path).unwrap().is_symlink());
    assert_eq!(
        fs::read_to_string(&real).unwrap(),
        "[terminal]\nfont_size = 18\n"
    );
    assert_eq!(files(&elsewhere), 1);
    assert!(screen.watcher.refresh().unwrap().is_none());

    fs::remove_file(&real).unwrap();
    assert!(
        screen
            .try_save(json!({"values": {"terminal.font_size": 9}}))
            .is_err()
    );
    assert!(fs::symlink_metadata(&screen.path).unwrap().is_symlink());
}

#[test]
fn the_same_users_may_read_the_file_after_a_save() {
    let mut screen = Screen::new("[terminal]\nfont_size = 15\n");
    // Compare the saved DACL. Even the success summary on stdout can change language.
    let rights = |path: &std::path::Path| {
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let list = dir.path().join("acl");
        let output = Command::new("icacls")
            .arg(path)
            .arg("/save")
            .arg(&list)
            .output()
            .unwrap();
        assert!(output.status.success());
        let saved = fs::read(list).unwrap();
        assert!(!saved.is_empty());
        saved
    };
    let inherited = rights(&screen.path);
    screen.values(json!({"terminal.font_size": 16}));
    assert!(rights(&screen.path) == inherited);
    // Only the owner, whatever the folder says.
    let output = Command::new("icacls")
        .arg(&screen.path)
        .args(["/grant:r", "*S-1-3-4:F", "/inheritance:r"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let own = rights(&screen.path);
    assert!(own != inherited);
    screen.values(json!({"terminal.font_size": 17}));
    assert!(rights(&screen.path) == own);
}

#[test]
fn a_file_in_wsl_keeps_its_mode() {
    let wsl = |args: &[&str]| {
        let output = Command::new("wsl.exe").arg("--exec").args(args).output();
        let output = output.unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let mut screen = Screen::below(&wsl(&["wslpath", "-w", "/tmp"]), "[terminal]\n");
    let name = screen.dir.path().file_name().unwrap().to_str().unwrap();
    let file = format!("/tmp/{name}/tavluk.toml");
    wsl(&["chmod", "600", &file]);
    screen.values(json!({"terminal.font_size": 16}));
    assert_eq!(wsl(&["stat", "-c", "%a", &file]), "600");
    assert_eq!(screen.text(), "[terminal]\nfont_size = 16\n");
    assert!(screen.watcher.refresh().unwrap().is_none());
}

#[test]
fn a_file_that_cannot_be_replaced_stays_as_it_was() {
    let text = "[terminal]\nfont_size = 15\n";
    let mut screen = Screen::new(text);
    let change = json!({"values": {"terminal.font_size": 18}, "aiKey": ""});
    let refused = |screen: &mut Screen| {
        let error = screen.try_save(change.clone()).unwrap_err();
        assert!(
            error.contains(STRINGS.get("config_destination_error")),
            "{error}"
        );
        assert_eq!(screen.text(), text);
        assert_eq!(files(&screen.dir), 1);
        assert_eq!(screen.watcher.settings().terminal.font_size, 15);
    };
    // Others may read it, but not replace it.
    let reader = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(&screen.path)
        .unwrap();
    refused(&mut screen);
    drop(reader);
    let writer = fs::File::options().append(true).open(&screen.path).unwrap();
    refused(&mut screen);
    drop(writer);
    let set = |readonly| {
        let mut permissions = fs::metadata(&screen.path).unwrap().permissions();
        permissions.set_readonly(readonly);
        fs::set_permissions(&screen.path, permissions).unwrap();
    };
    set(true);
    let path = screen.path.clone();
    refused(&mut screen);
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    fs::set_permissions(&path, permissions).unwrap();
    assert!(screen.save(change.clone()).saved.is_some());
}

#[test]
fn the_form_identifies_invalid_settings_without_exposing_their_values() {
    let mut screen = Screen::new(
        "[terminal]\nfont_size = 0\nscrollback = 1000\n[new_tab]\nshell = 'wsl'\ndirectory = 'C:\\work'\n",
    );
    let form = json!(screen.form());
    assert_eq!(
        form["invalid"],
        json!(["terminal.font_size", "new_tab.directory"])
    );
    assert_eq!(form["values"]["terminal.font_size"], 15);
    assert_eq!(form["values"]["new_tab.directory"], "~");
    let saved = screen.values(json!({
        "terminal.font_size": 15, "new_tab.shell": "powershell", "new_tab.directory": "~"
    }));
    assert_eq!(json!(saved.form)["invalid"], json!([]));
    assert_eq!(screen.watcher.settings().new_tab.directory, "~");
}

#[test]
fn an_external_shell_change_can_bring_a_skipped_profile_back() {
    let text = "[new_tab]\nshell = 'wsl'\n[[profiles]]\nname = 'A'\ndirectory = 'C:\\work'\n\
                [[profiles]]\nname = 'B'\n";
    let mut screen = Screen::new(text);
    let form = screen.form();
    assert_eq!(json!(form.profiles), json!([{"from": 1, "name": "B"}]));
    let outside = text.replace("'wsl'", "'powershell'");
    fs::write(&screen.path, &outside).unwrap();
    let outcome = screen
        .send(json!({
            "profiles": [{"from": 1, "name": "C"}],
            "stamps": form.stamps,
        }))
        .unwrap();
    assert_eq!(outcome.changed, ["profiles"]);
    assert_eq!(screen.text(), outside);
    let mut profiles = outcome.form.profiles;
    assert_eq!(profiles.len(), 2);
    profiles[1].name = "C".into();
    let saved = screen
        .send(json!({"profiles": profiles, "stamps": outcome.form.stamps}))
        .unwrap();
    assert!(saved.saved.is_some());
    assert_eq!(screen.text(), outside.replace("'B'", "\"C\""));
}

#[test]
fn a_new_shell_has_to_fit_the_folder_and_the_profiles() {
    let text = "[new_tab]\nshell = 'wsl'\ndirectory = '/home'\n";
    let mut screen = Screen::new(text);
    let change = json!({"values": {"new_tab.shell": "powershell"}});
    assert_eq!(
        screen.try_save(change.clone()).unwrap().invalid,
        ["new_tab.directory"]
    );
    assert_eq!(screen.text(), text);

    let text = "[new_tab]\nshell = 'wsl'\n[[profiles]]\nname = 'x'\ncommand = 1\n\
                [[profiles]]\nname = 'A'\ndirectory = '/home'\n";
    let mut screen = Screen::new(text);
    let form = screen.form();
    // The shell of a new tab is not a shell of the profile.
    assert_eq!(
        json!(form.profiles),
        json!([{"from": 1, "name": "A", "directory": "/home"}])
    );
    let error = screen.try_save(change).unwrap_err();
    assert!(error.contains(" profiles[2].directory ") && !error.contains("profiles[1]"));
    assert_eq!(screen.text(), text);
    let change = json!({"values": {"new_tab.shell": "powershell"}, "profiles": form.profiles});
    let outcome = screen.try_save(change).unwrap();
    assert_eq!(outcome.invalid, ["profiles.0.directory"]);
    screen.save(json!({
        "values": {"new_tab.shell": "powershell"},
        "profiles": [{"from": 1, "name": "A", "directory": "/home", "shell": "wsl"}],
    }));
    let expected = text.replacen("'wsl'", "\"powershell\"", 1) + "shell = \"wsl\"\n";
    assert_eq!(screen.text(), expected);
}

#[test]
fn a_list_of_profiles_in_one_line_stays_in_one_line() {
    let text = "profiles = [{ name = \"A\" }, 42, { name = \"B\" }] # mine\n";
    let mut screen = Screen::new(text);
    let form = screen.form();
    assert_eq!(
        json!(form.profiles),
        json!([{"from": 0, "name": "A"}, {"from": 2, "name": "B"}])
    );
    let mut skipped = screen.try_save(json!({"profiles": [{"from": 1, "name": "x"}]}));
    assert!(skipped.unwrap_err().contains(" profiles "));
    skipped =
        screen.try_save(json!({"profiles": [{"from": 0, "name": "A"}, {"from": 0, "name": "A"}]}));
    assert!(skipped.is_err());
    for (list, expected) in [
        (
            json!([{"from": 0, "name": "A", "command": "a"}, {"from": 2, "name": "C"}]),
            r#"[{ name = "A", command = "a" }, 42, { name = "C" }]"#,
        ),
        (
            json!([{"from": 2, "name": "B"}, {"from": 0, "name": "A"}]),
            r#"[{ name = "B" }, { name = "A" }, 42]"#,
        ),
        (json!([{"from": 2, "name": "B"}]), r#"[42, { name = "B" }]"#),
        (json!([]), "[42]"),
        (
            json!([{"name": "N", "directory": r"C:\n"}, {"from": 0, "name": "A"}, {"from": 2, "name": "B"}]),
            r#"[{ name = "N", directory = 'C:\n' }, { name = "A" }, 42, { name = "B" }]"#,
        ),
    ] {
        lists(text, list, &format!("profiles = {expected} # mine\n"));
    }
    lists(
        "profiles = []\n",
        json!([{"name": "A", "shell": "wsl"}, {"name": "B"}]),
        "profiles = [{ name = \"A\", shell = \"wsl\" }, { name = \"B\" }]\n",
    );
    let lines = "profiles = [ # all\n  { name = \"A\" }, # a, first\n\n  # apart\n\n  # about B\n  { name = \"B\" }, # b\n  { name = \"C\" } # c\n  # end\n]\n";
    lists(
        lines,
        json!([{"from": 2, "name": "C"}, {"from": 1, "name": "B"}, {"name": "D"}]),
        "profiles = [ # all\n\n  # apart\n\n  { name = \"C\" }, # c\n  # about B\n  { name = \"B\" }, # b\n  { name = \"D\" }\n  # end\n]\n",
    );
    lists(
        lines,
        json!([{"from": 0, "name": "A"}]),
        "profiles = [ # all\n  { name = \"A\" } # a, first\n\n  # apart\n  # end\n]\n",
    );
}

const PROFILES: &str = include_str!("fixtures/settings_edit/profiles_with_comments.toml");

#[test]
fn icons_follow_their_profiles_and_clear_without_rewriting_other_fields() {
    let first = "[[profiles]]\nname = 'A' # a\ncommand = 'x'\n";
    let second = "[[profiles]]\nname = 'A' # b\nicon = 'rgba:AA==' # b\n";
    let mut screen = Screen::new(&format!("{first}{second}"));
    let glyph = r#"glyph:["A",""]"#;
    let outcome = screen.profiles(json!([
        {"from": 1, "name": "A", "icon": "rgba:AA=="},
        {"from": 0, "name": "A", "command": "x", "icon": glyph}
    ]));
    let saved = outcome.saved.unwrap();
    assert_eq!(saved.profiles.last().unwrap().icon.as_deref(), Some(glyph));
    assert!(screen.text().starts_with(&format!("{second}{first}")));
    let mut profiles = screen.form().profiles;
    assert_eq!(profiles[0].icon.as_deref(), Some("rgba:AA=="));
    assert_eq!(profiles[1].icon.as_deref(), Some(glyph));
    profiles[1].icon = None;
    screen.profiles(json!(profiles));
    assert_eq!(screen.text(), format!("{second}{first}"));
}

#[test]
fn adding_and_removing_a_built_in_override_keeps_the_default_command() {
    let mut screen = Screen::new("");
    let name = STRINGS.get("codex_default_profile_name");
    let glyph = r#"glyph:["A",""]"#;
    let outcome = screen.profiles(json!([{"name": name, "command": "codex", "icon": glyph}]));
    let saved = outcome.saved.unwrap();
    assert_eq!(saved.profiles.len(), 2);
    assert_eq!(saved.profiles[1].command.as_deref(), Some("codex"));
    assert_eq!(saved.profiles[1].icon.as_deref(), Some(glyph));
    let restored = screen.profiles(json!([])).saved.unwrap();
    assert_eq!(restored.profiles[1].command.as_deref(), Some("codex"));
    assert!(restored.profiles[1].icon.is_none());
}

#[test]
fn profiles_are_changed_in_place_with_only_the_fields_that_differ() {
    let list = |a: Value, c: Value| json!([a, {"from": 2, "name": "B"}, c]);
    let a = json!({"from": 0, "name": "A", "command": "x"});
    let c = json!({"from": 3, "name": "C", "shell": "wsl"});
    let mut screen = Screen::new(PROFILES);
    assert_eq!(json!(screen.form().profiles), list(a.clone(), c.clone()));
    assert!(screen.profiles(list(a.clone(), c)).saved.is_none());
    lists(
        PROFILES,
        list(
            a,
            json!({"from": 3, "name": "C2", "directory": "/srv", "shell": "wsl"}),
        ),
        &PROFILES
            .replace("\"C\"", "\"C2\"")
            .replace("shell = 'wsl'\n", "shell = 'wsl'\ndirectory = \"/srv\"\n"),
    );
    lists(
        PROFILES,
        list(
            json!({"from": 0, "name": "A"}),
            json!({"from": 3, "name": "C", "shell": "pwsh"}),
        ),
        &PROFILES
            .replace("command = 'x'\n", "")
            .replace("shell = 'wsl'\n", "shell = \"pwsh\"\n"),
    );
}

#[test]
fn profiles_move_with_their_comments_and_a_faulty_one_follows_its_neighbour() {
    let a = json!({"from": 0, "name": "A", "command": "x"});
    let b = json!({"from": 2, "name": "B"});
    let c = json!({"from": 3, "name": "C", "shell": "wsl"});
    let block_a = include_str!("fixtures/settings_edit/original_first_profile.toml");
    let faulty = include_str!("fixtures/settings_edit/original_invalid_profile.toml");
    let block_b = "# about B\n[[profiles]]\nname = \"B\"\n";
    let block_c = "[[profiles]]\nname = \"C\"\nshell = 'wsl'\n";
    let terminal = "[terminal]\nfont_size = 15\n";
    assert_eq!(
        PROFILES,
        format!(
            "# mine\n\n{block_a}\n# apart\n\n{faulty}\n{block_b}\n{terminal}\n{block_c}\n# end\n"
        )
    );
    lists(
        PROFILES,
        json!([c, b, a]),
        &format!(
            "# mine\n\n{block_c}\n# apart\n\n{block_b}\n{block_a}\n{terminal}\n{faulty}\n# end\n"
        ),
    );
    lists(
        PROFILES,
        json!([b, c]),
        &format!("# mine\n\n# apart\n\n{faulty}\n{block_b}\n{terminal}\n{block_c}\n# end\n"),
    );
    lists(
        PROFILES,
        json!([a, b]),
        &format!("# mine\n\n{block_a}\n# apart\n\n{faulty}\n{block_b}\n{terminal}\n# end\n"),
    );
    let new = "[[profiles]]\nname = \"N\"\ncommand = \"n\"\n";
    let n = json!({"name": "N", "command": "n"});
    lists(
        PROFILES,
        json!([a, n, b, c, n]),
        &format!(
            "# mine\n\n{block_a}\n# apart\n\n{faulty}\n{new}\n{block_b}\n{terminal}\n{block_c}\n# end\n\n{new}"
        ),
    );
    lists(
        PROFILES,
        json!([n]),
        &format!("# mine\n\n# apart\n\n{faulty}\n{new}\n{terminal}\n# end\n"),
    );
    let mut screen = Screen::new(PROFILES);
    let outcome = screen.profiles(json!([c, b, a]));
    let saved: Vec<_> = outcome
        .saved
        .unwrap()
        .profiles
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(
        saved,
        [
            STRINGS.get("claude_default_profile_name"),
            STRINGS.get("codex_default_profile_name"),
            "C",
            "B",
            "A"
        ]
    );
}

#[test]
fn a_profile_takes_nothing_of_another_table_along() {
    let a = "[[profiles]]\nname = \"A\"\n";
    for above in [
        "# Tavluk\n",
        "[notifications]\n# enabled = true\n",
        "[notifications]\nagent_text = false\n# enabled = true\n",
        "[[\"\".profiles]]\nname = \"X\"\n",
        "[[x.profiles]]\nname = \"X\"\n",
    ] {
        lists(&format!("{above}{a}"), json!([]), above);
    }
    // Among profiles, a comment belongs to the one below it.
    let b = "# about B\n[[profiles]]\nname = \"B\"\n";
    lists(&format!("{a}{b}"), json!([{"from": 0, "name": "A"}]), a);
}

#[test]
fn profiles_come_and_go_without_a_trace() {
    let new = json!([{"name": STRINGS.get("user_web_profile_name"), "command": "claude", "shell": "wsl:Ubuntu", "directory": "~/dev"}, {"name": "B"}]);
    let web = "[[profiles]]\nname = \"Web\"\ncommand = \"claude\"\nshell = \"wsl:Ubuntu\"\ndirectory = \"~/dev\"\n";
    let mut screen = Screen::new(&template());
    screen.profiles(new.clone());
    let expected = template().replace(
        "\n[keys]\n",
        &format!("\n{web}\n[[profiles]]\nname = \"B\"\n\n[keys]\n"),
    );
    assert_eq!(screen.text(), expected);
    screen.profiles(json!([{"from": 0, "name": STRINGS.get("user_web_profile_name"), "command": "claude", "shell": "wsl:Ubuntu", "directory": "~/dev"}]));
    assert_eq!(
        screen.text(),
        template().replace("\n[keys]\n", &format!("\n{web}\n[keys]\n"))
    );
    screen.profiles(json!([]));
    assert_eq!(screen.text(), template());

    // Without a section to stand behind, it goes to the end.
    lists(
        "[notifications]\n# enabled = true\n",
        new,
        &format!("[notifications]\n# enabled = true\n\n{web}\n[[profiles]]\nname = \"B\"\n"),
    );
    lists("[[profiles]]\nname = \"A\"", json!([]), "");
    lists(
        "[[profiles]]\nname = \"A\"\n[[profiles]]\nname = \"B\"\n",
        json!([{"from": 0, "name": "A"}]),
        "[[profiles]]\nname = \"A\"\n",
    );
}

#[test]
fn the_watcher_has_the_new_settings_at_once() {
    let mut screen = Screen::new("[agents]\nmessages = 'group'\n[update]\nauto = false\n");
    let outcome = screen.values(json!({
        "agents.messages": null,
        "update.auto": null,
        "notifications.enabled": false,
        "keys.copy": ["F8"],
    }));
    let saved = outcome.saved.unwrap();
    for settings in [&saved, &screen.watcher.settings()] {
        assert_eq!(settings.messages, Setting::Off);
        assert!(settings.auto_update && !settings.enabled);
        assert_eq!(settings.keys["copy"], ["F8"]);
    }
    assert!(screen.watcher.refresh().unwrap().is_none());
    std::thread::sleep(Duration::from_millis(300));
    assert!(screen.watcher.refresh().unwrap().is_none());

    // What an editor has just written counts at once for the screen.
    fs::write(&screen.path, "").unwrap();
    assert!(screen.form().set.is_empty());
}

#[test]
fn the_page_never_gets_the_source_of_a_key_or_a_wrong_value() {
    let form = |text: &str| {
        let screen = Screen::new(text);
        let form = json!(screen.form());
        let page = json!(screen.watcher.settings());
        for hidden in ["hidden", "HIDDEN", "reasoning"] {
            assert!(!form.to_string().contains(hidden), "{hidden}: {form}");
            assert!(!page.to_string().contains(hidden), "{hidden}: {page}");
        }
        form
    };
    let one = form(
        "[notifications.ai]\nurl = 'http://u:hidden@host/v1'\nmodel = 'm'\ntimeout = 500\n\
         api_key_command = ['hidden']\noptions = { reasoning = 'hidden' }\n",
    );
    let value =
        |form: &Value, name: &str| form["values"][format!("notifications.ai.{name}")].clone();
    assert_eq!(value(&one, "url"), Value::Null);
    assert_eq!(value(&one, "model"), "m");
    assert_eq!(value(&one, "timeout"), 10);
    assert_eq!(one["keySource"], "file");
    assert_eq!(one["hasKey"], false);
    let set = [
        "notifications.ai.url",
        "notifications.ai.model",
        "notifications.ai.timeout",
    ];
    assert_eq!(one["set"], json!(set));
    assert!(one.get("error").is_none());

    let two = form(
        "[notifications]\nai = { url = 'http://host/v1/', model = \"hidden\\n\", api_key_env = 'HIDDEN' }\n",
    );
    assert_eq!(value(&two, "url"), "http://host/v1");
    assert_eq!(value(&two, "model"), Value::Null);
    assert_eq!(two["keySource"], "file");
    assert_eq!(
        form("[notifications.ai]\napi_key_env = 1\n")["keySource"],
        "file"
    );
    let plain = form(&template());
    assert_eq!(plain["keySource"], "entered");
    assert_eq!(value(&json!({"values": plain["defaults"]}), "timeout"), 10);
    assert_eq!(plain["values"], plain["defaults"]);
}

#[test]
fn the_key_follows_the_address_that_is_valid_after_the_change() {
    const KEY: &str = "sk-secret";
    let a = json!({"notifications.ai.url": "http://127.0.0.1:1/a", "notifications.ai.model": "m"});
    let b = json!({"notifications.ai.url": "http://127.0.0.1:1/b"});
    let mut screen = Screen::new(&template());
    let stored = |screen: &Screen| fs::read(screen.dir.path().join("ai-key.bin")).ok();

    // Without an address there is nothing that the key could belong to.
    let outcome = screen.save(json!({ "aiKey": KEY }));
    assert!(
        outcome
            .key_error
            .unwrap()
            .in_locale(Locale::Ja)
            .contains(STRINGS.get("endpoint_changed_fragment"))
    );
    assert!(stored(&screen).is_none());

    let outcome = screen.save(json!({"values": a, "aiKey": KEY}));
    assert!(outcome.key_error.is_none() && outcome.form.has_key);
    assert!(!json!(outcome).to_string().contains(KEY));
    let first = stored(&screen).unwrap();
    // The new address counts, as Windows opens the key only together with it.
    let settings = screen.watcher.settings();
    let address = settings.ai.as_ref().unwrap().url.clone();
    assert_eq!(address, "http://127.0.0.1:1/a");

    let text = screen.text();
    let outcome = screen.save(json!({"aiKey": "other"}));
    assert!(outcome.saved.is_none() && outcome.form.has_key);
    assert_ne!(stored(&screen).unwrap(), first);
    assert_eq!(screen.text(), text);

    assert!(outcome.form.key_fits);
    let outcome = screen.save(json!({"values": b, "aiKey": "  "}));
    let error = outcome.key_error.unwrap();
    assert!(outcome.saved.is_some() && outcome.form.has_key);
    assert!(!outcome.form.key_fits);
    assert!(
        error
            .in_locale(Locale::Ja)
            .contains(STRINGS.get("key_control_character_fragment"))
    );
    let wire = serde_json::to_value(error).unwrap();
    for (locale, catalog) in [
        ("en", include_str!("../i18n/en.json")),
        ("ja", include_str!("../i18n/ja.json")),
    ] {
        let catalog: Value = serde_json::from_str(catalog).unwrap();
        assert_eq!(wire[locale], catalog["ai"]["AiKeyControl"]);
    }
    assert_eq!(
        outcome.form.values["notifications.ai.url"],
        b["notifications.ai.url"]
    );

    let old = screen.text();
    fs::write(&screen.path, old.replace("\nmodel = ", "\n# model = ")).unwrap();
    assert!(!screen.form().key_fits);
    fs::write(&screen.path, old).unwrap();

    let gone = json!({"notifications.ai.url": null, "notifications.ai.model": null});
    let outcome = screen.save(json!({"values": gone, "aiKey": KEY}));
    assert!(outcome.saved.is_some() && outcome.key_error.is_some());
    let outcome = screen.save(json!({"aiKey": ""}));
    assert!(outcome.key_error.is_none() && !outcome.form.has_key);
    assert!(stored(&screen).is_none());
    assert!(screen.save(json!({"aiKey": ""})).key_error.is_none());

    let mut screen = Screen::new(HAND);
    let error = screen.save(json!({ "aiKey": KEY })).key_error.unwrap();
    for locale in [Locale::En, Locale::Ja] {
        let message = error.in_locale(locale);
        assert!(message.contains("api_key_command") && !message.contains(KEY));
    }
    assert!(stored(&screen).is_none());

    let mut screen = Screen::new(&template());
    fs::create_dir(screen.dir.path().join("ai-key.bin")).unwrap();
    let outcome = screen.try_save(json!({"values": a, "aiKey": KEY})).unwrap();
    assert_eq!(outcome.saved.unwrap().ai.unwrap().model, "m");
    let error = outcome.key_error.unwrap();
    assert!(
        error
            .in_locale(Locale::Ja)
            .contains(STRINGS.get("save_failed_fragment"))
    );
    for locale in [Locale::En, Locale::Ja] {
        assert!(!error.in_locale(locale).contains(KEY));
    }
    assert!(!outcome.form.has_key);
}
