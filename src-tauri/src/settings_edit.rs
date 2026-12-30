//! What the settings screen needs: the settings with their place in the file,
//! and changes of `tavluk.toml` that keep what the user wrote by hand.

use crate::{
    ai::Service,
    files::{self, Staged},
    language::{Locale, LocalizedText, Text, text as message},
    messages::Setting,
    settings::{self, Diagnostic, Settings, Watcher, invalid},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use std::{
    collections::{BTreeMap, BTreeSet, hash_map::RandomState},
    fs::{self, File},
    hash::{BuildHasher, Hash, Hasher},
    io::{self, ErrorKind, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    sync::LazyLock,
};
use text::{Slot, arrange, put, take};
use toml::{Table, Value};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
};

pub mod agent;
mod text;

/// All that the page may change besides `keys.<action>` and the profiles.
/// `api_key_command` starts a program: it must never come from the page.
const KEYS: [&str; 35] = [
    "app.font_families",
    "terminal.scrollback",
    "terminal.font_size",
    "terminal.line_height",
    "terminal.font_families",
    "new_tab.shell",
    "new_tab.directory",
    "links.html",
    "links.markdown",
    "links.text",
    "links.image",
    "links.web",
    "links.commit",
    "links.extensions",
    "links.codex_paths",
    "update.auto",
    "agents.messages",
    "agents.auto_send",
    "agents.early_messages",
    "agents.claude_scroll_speed",
    "agents.codex_scroll_speed",
    "agents.settings",
    "agents.replies",
    "agents.codex_questions",
    "notifications.enabled",
    "notifications.agent_text",
    "notifications.sound_volume",
    "notifications.sound_question",
    "notifications.sound_blocked",
    "notifications.sound_done",
    "notifications.sound_error",
    "notifications.sound_message",
    "notifications.ai.url",
    "notifications.ai.model",
    "notifications.ai.timeout",
];
const FIELDS: [&str; 5] = ["name", "command", "shell", "directory", "icon"];

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Own {
    /// The index in the list of the file. A new profile has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<usize>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}

impl Own {
    fn field(&self, name: &str) -> Option<&str> {
        match name {
            "name" => Some(&self.name),
            "icon" => self.icon.as_deref(),
            "command" => self.command.as_deref(),
            "shell" => self.shell.as_deref(),
            "directory" => self.directory.as_deref(),
            _ => unreachable!(),
        }
    }
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Form {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub values: BTreeMap<&'static str, Json>,
    pub defaults: BTreeMap<&'static str, Json>,
    pub set: Vec<&'static str>,
    pub invalid: Vec<&'static str>,
    pub keys: BTreeMap<String, Vec<String>>,
    pub stamps: BTreeMap<&'static str, String>,
    pub profiles: Vec<Own>,
    pub key_source: &'static str,
    pub has_key: bool,
    /// False if the registered key belongs to another address than the one in the file.
    pub key_fits: bool,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Change {
    /// `null` removes a key from the file.
    pub values: BTreeMap<String, Json>,
    pub profiles: Option<Vec<Own>>,
    pub stamps: BTreeMap<String, String>,
    pub ai_key: Option<String>,
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub form: Form,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved: Option<Settings>,
    pub changed: Vec<&'static str>,
    pub invalid: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_error: Option<LocalizedText>,
}

/// One state of the file.
struct Reading {
    table: Table,
    settings: Settings,
    error: Option<String>,
}

#[derive(Default)]
struct Step {
    reading: Option<Reading>,
    saved: bool,
    changed: Vec<&'static str>,
    invalid: Vec<String>,
}

struct Rendered {
    reading: Reading,
    invalid: Vec<String>,
    content: Option<String>,
}

/// An agent approval covers the exact source and result and may expire before replacement.
struct ApprovedFile<'a> {
    path: &'a Path,
    before: &'a [u8],
    after: &'a [u8],
    still_authorized: &'a mut dyn FnMut() -> bool,
}

fn action(key: &str) -> Option<&str> {
    key.strip_prefix("keys.").filter(|name| {
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    })
}

/// Values that have to change together count as one for a change from outside.
fn group(key: &str) -> &'static str {
    match key {
        "new_tab.shell" | "new_tab.directory" => "new_tab",
        "notifications.ai.url" | "notifications.ai.model" => "notifications.ai",
        key => KEYS.into_iter().find(|k| *k == key).unwrap_or("keys"),
    }
}

fn groups() -> impl Iterator<Item = &'static str> {
    let all: BTreeSet<_> = KEYS.iter().map(|key| group(key)).collect();
    all.into_iter().chain(["keys", "profiles"])
}

fn lookup<'a>(table: &'a Table, key: &str) -> Option<&'a Value> {
    let mut names = key.split('.');
    let first = table.get(names.next()?)?;
    names.try_fold(first, |value, name| value.as_table()?.get(name))
}

fn feed(value: &Value, hasher: &mut impl Hasher) {
    std::mem::discriminant(value).hash(hasher);
    match value {
        Value::String(s) => s.hash(hasher),
        Value::Integer(n) => n.hash(hasher),
        Value::Float(n) => n.to_bits().hash(hasher),
        Value::Boolean(b) => b.hash(hasher),
        Value::Datetime(d) => d.to_string().hash(hasher),
        Value::Array(list) => {
            list.len().hash(hasher);
            list.iter().for_each(|value| feed(value, hasher));
        }
        Value::Table(table) => {
            table.len().hash(hasher);
            let sorted: BTreeMap<_, _> = table.iter().collect();
            for (name, value) in sorted {
                name.hash(hasher);
                feed(value, hasher);
            }
        }
    }
}

fn stamp(table: &Table, group: &str) -> String {
    // With a secret of this process, the page cannot guess a value from its stamp.
    static SEED: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    let mut hasher = SEED.build_hasher();
    let keys: &[&str] = match group {
        "new_tab" => &["new_tab.shell", "new_tab.directory"],
        // A different default shell can make a skipped profile part of the list.
        "profiles" => &["profiles", "new_tab.shell"],
        // A key from the file goes to the address on the screen, which has to ask before.
        "notifications.ai" => &[
            "notifications.ai.url",
            "notifications.ai.model",
            "notifications.ai.api_key_env",
            "notifications.ai.api_key_command",
        ],
        group => &[group],
    };
    for key in keys {
        let value = lookup(table, key);
        value.is_some().hash(&mut hasher);
        if let Some(value) = value {
            feed(value, &mut hasher);
        }
    }
    format!("{:016x}", hasher.finish())
}

fn values(settings: &Settings, table: &Table) -> BTreeMap<&'static str, Json> {
    let ai = |name: &str| lookup(table, &format!("notifications.ai.{name}"));
    let terminal = &settings.terminal;
    let link = |kind: &str| match settings.links[kind].as_slice() {
        [mode] if matches!(mode.as_str(), "none" | "windows" | "tavluk") => json!(mode),
        args => json!(args),
    };
    // Keep the order in the file for the form. Only show a validated list.
    let extensions = if settings.link_extensions.is_empty() {
        json!([])
    } else {
        json!(lookup(table, "links.extensions"))
    };
    KEYS.into_iter()
        .zip([
            json!(settings.app.font_families),
            json!(terminal.scrollback),
            json!(terminal.font_size),
            json!(terminal.line_height),
            json!(terminal.font_families),
            json!(settings.new_tab.shell),
            json!(settings.new_tab.directory),
            link("html"),
            link("markdown"),
            link("text"),
            link("image"),
            link("web"),
            link("commit"),
            extensions,
            json!(settings.codex_link_paths),
            json!(settings.auto_update),
            json!(match settings.messages {
                Setting::Off => "off",
                Setting::Group => "group",
                Setting::All => "all",
            }),
            json!(settings.auto_send),
            json!(settings.early_messages),
            json!(settings.claude_scroll_speed),
            json!(settings.codex_scroll_speed),
            json!(settings.agent_settings),
            json!(settings.agent_replies),
            json!(settings.codex_questions),
            json!(settings.enabled),
            json!(settings.agent_text),
            json!(settings.sound_volume),
            json!(settings.sounds.question),
            json!(settings.sounds.blocked),
            json!(settings.sounds.done),
            json!(settings.sounds.error),
            json!(settings.sounds.message),
            json!(ai("url").and_then(settings::ai_url)),
            json!(ai("model").and_then(settings::ai_model)),
            json!(ai("timeout").and_then(settings::ai_timeout).unwrap_or(10)),
        ])
        .collect()
}

fn list(table: &Table) -> &[Value] {
    table
        .get("profiles")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn own_profiles(table: &Table, settings: &Settings) -> Vec<Own> {
    let field = |value: &Value, name: &str| value.get(name)?.as_str().map(String::from);
    list(table)
        .iter()
        .enumerate()
        .filter(|(index, value)| {
            settings::parse_preset(index + 1, value, &settings.new_tab, &mut vec![]).is_some()
        })
        .map(|(index, value)| Own {
            from: Some(index),
            name: field(value, "name").unwrap_or_default(),
            icon: field(value, "icon"),
            command: field(value, "command"),
            shell: field(value, "shell"),
            directory: field(value, "directory"),
        })
        .collect()
}

fn key_from_file(table: &Table) -> bool {
    ["api_key_env", "api_key_command"]
        .iter()
        .any(|name| lookup(table, &format!("notifications.ai.{name}")).is_some())
}

impl Reading {
    fn form(&self, ai: &Service) -> Form {
        let Self {
            table,
            settings,
            error,
        } = self;
        let shown = values(settings, table);
        Form {
            error: error.clone(),
            defaults: values(&Settings::default(), &Table::new()),
            set: KEYS
                .into_iter()
                .filter(|key| lookup(table, key).is_some())
                .collect(),
            invalid: KEYS
                .into_iter()
                .filter(|key| {
                    lookup(table, key).is_some()
                        && settings.errors.contains(&Diagnostic::invalid(key))
                })
                .collect(),
            keys: settings.keys.clone(),
            stamps: groups().map(|group| (group, stamp(table, group))).collect(),
            profiles: own_profiles(table, settings),
            key_source: if key_from_file(table) {
                "file"
            } else {
                "entered"
            },
            has_key: ai.has_key(),
            key_fits: shown["notifications.ai.url"]
                .as_str()
                .is_none_or(|url| ai.has_key_for(url)),
            values: shown,
        }
    }

    fn differs(&self, change: &Change, touched: BTreeSet<&'static str>) -> Vec<&'static str> {
        touched
            .into_iter()
            .filter(|group| change.stamps.get(*group) != Some(&stamp(&self.table, group)))
            .collect()
    }

    fn store_key(&self, ai: &Service, key: &str) -> Result<(), Text> {
        if key.is_empty() {
            return ai.delete_text();
        }
        if key_from_file(&self.table) {
            return Err(Text::AiKeyFromFile);
        }
        let Some(target) = &self.settings.ai else {
            return Err(Text::AiCheckEndpointModel);
        };
        ai.save_text(&self.settings, &target.url, Some(key))
    }
}

/// The value for the file, or none if no text of a setting can hold it.
fn written(key: &str, value: &Json) -> Option<Value> {
    let texts = || -> Option<Vec<String>> {
        let list = value.as_array()?.iter();
        list.map(|item| item.as_str().map(String::from)).collect()
    };
    if action(key).is_some() {
        let mut keys = texts().filter(|keys| !keys.iter().any(String::is_empty))?;
        return Some(match keys.len() {
            0 => "".into(),
            1 => keys.remove(0).into(),
            _ => keys.into(),
        });
    }
    if matches!(
        key,
        "agents.claude_scroll_speed" | "agents.codex_scroll_speed"
    ) {
        let n = value.as_i64()?;
        return settings::agent_scroll_speed(n).map(|_| Value::Integer(n));
    }
    if key == "links.extensions" {
        let rows: Vec<Vec<String>> = serde_json::from_value(value.clone()).ok()?;
        return Some(Value::Array(rows.into_iter().map(Value::from).collect()));
    }
    if key == "notifications.sound_volume" {
        let n = value.as_i64()?;
        return settings::SOUND_VOLUME_RANGE
            .contains(&n)
            .then_some(Value::Integer(n));
    }
    match value {
        Json::Bool(b) => Some((*b).into()),
        Json::String(s) => Some(s.as_str().into()),
        Json::Number(n) if key == "terminal.line_height" => n.as_f64().map(Value::Float),
        Json::Number(n) => n
            .as_i64()
            .map(Value::Integer)
            .or_else(|| n.as_f64().map(Value::Float)),
        Json::Array(_) => texts().map(Value::from),
        Json::Null | Json::Object(_) => None,
    }
}

fn same(key: &str, old: &Value, new: &Value) -> bool {
    if action(key).is_some() {
        return settings::key_texts(old) == settings::key_texts(new);
    }
    match (old, new) {
        (Value::Integer(old), Value::Float(new)) => *old as f64 == *new,
        _ => old == new,
    }
}

/// The new text of the file, and what it holds besides the values that were sent.
struct Draft {
    text: String,
    invalid: Vec<String>,
    /// For each profile in the new text its index in the list that was sent,
    /// or none for one that the reader skips.
    profiles: Option<Vec<Option<usize>>>,
}

fn edit_profiles(
    mut text: String,
    old: &Reading,
    sent: &[Own],
) -> Result<(String, Vec<Option<usize>>), String> {
    let refused = || invalid("profiles");
    if old
        .table
        .get("profiles")
        .is_some_and(|value| !value.is_array())
    {
        return Err(refused());
    }
    let all = list(&old.table);
    let mut accepted: BTreeSet<_> = own_profiles(&old.table, &old.settings)
        .iter()
        .filter_map(|profile| profile.from)
        .collect();
    let skipped: Vec<_> = (0..all.len())
        .filter(|index| !accepted.contains(index))
        .collect();
    for profile in sent {
        let Some(from) = profile.from else { continue };
        if !accepted.remove(&from) {
            return Err(refused());
        }
        for name in FIELDS {
            let value = profile.field(name);
            if all[from].get(name).and_then(Value::as_str) != value {
                let index = from.to_string();
                let path = ["profiles", &index, name];
                text = match value {
                    Some(value) => put(&text, &path, &Value::from(value).to_string())?,
                    None => take(&text, &path)?,
                };
            }
        }
    }
    // A skipped one stays behind the one it stood behind, as far as that is still there.
    let kept = &sent
        .iter()
        .filter_map(|profile| profile.from)
        .collect::<BTreeSet<_>>();
    let behind = |anchor: Option<usize>| {
        skipped
            .iter()
            .filter(move |&&index| kept.range(..index).next_back().copied() == anchor)
            .map(|&index| (Slot::Old(index), None))
            .collect::<Vec<_>>()
    };
    let mut order = behind(None);
    for (position, profile) in sent.iter().enumerate() {
        let slot = match profile.from {
            Some(from) => Slot::Old(from),
            None => Slot::New(
                FIELDS
                    .into_iter()
                    .filter_map(|name| {
                        let value = profile.field(name)?;
                        Some((name, Value::from(value).to_string()))
                    })
                    .collect(),
            ),
        };
        order.push((slot, Some(position)));
        if profile.from.is_some() {
            order.extend(behind(profile.from));
        }
    }
    let (order, origins): (Vec<_>, Vec<_>) = order.into_iter().unzip();
    Ok((arrange(&text, &order)?, origins))
}

fn edit(text: &str, old: &Reading, change: &Change) -> Result<Draft, String> {
    let mut draft = Draft {
        text: text.into(),
        invalid: vec![],
        profiles: None,
    };
    let actions = change.values.keys().filter(|key| action(key).is_some());
    for key in KEYS.into_iter().chain(actions.map(String::as_str)) {
        let Some(value) = change.values.get(key) else {
            continue;
        };
        let path: Vec<_> = key.split('.').collect();
        if value.is_null() {
            draft.text = take(&draft.text, &path)?;
            continue;
        }
        let Some(value) = written(key, value) else {
            draft.invalid.push(key.into());
            continue;
        };
        if !lookup(&old.table, key).is_some_and(|old| same(key, old, &value)) {
            draft.text = put(&draft.text, &path, &value.to_string())?;
        }
    }
    if let Some(sent) = &change.profiles {
        let (text, origins) = edit_profiles(draft.text, old, sent)?;
        draft.text = text;
        draft.profiles = Some(origins);
    }
    Ok(draft)
}

/// The names of the values that the reader does not accept. An error of another
/// place that was not there before is a text to show.
fn check(
    draft: Draft,
    old: &Settings,
    new: &Settings,
    change: &Change,
) -> Result<Vec<String>, String> {
    let mut wrong = draft.invalid;
    let mut errors = new.errors.clone();
    let mut remove = |diagnostic: Diagnostic| {
        let before = errors.len();
        errors.retain(|error| *error != diagnostic);
        errors.len() < before
    };
    for key in KEYS {
        let diagnostic = Diagnostic::invalid(key);
        let sent = change.values.contains_key(key);
        // The form hides invalid extension rows. Never replace the unseen list.
        if key == "links.extensions" && sent && !old.link_extensions_valid() {
            remove(diagnostic);
            wrong.push(key.into());
        } else if (sent || !old.errors.contains(&diagnostic)) && remove(diagnostic) {
            wrong.push(key.into());
        }
    }
    for (index, origin) in draft.profiles.iter().flatten().enumerate() {
        if let Some(sent) = origin {
            for field in FIELDS {
                if remove(Diagnostic::skipped(index + 1, Some(field))) {
                    wrong.push(format!("profiles.{sent}.{field}"));
                }
            }
        }
    }
    if !wrong.is_empty() {
        return Ok(wrong);
    }
    // The number of a skipped profile can be another one now.
    let skipped = |error: &Diagnostic| {
        error.skipped_profile().is_some_and(|profile| {
            draft
                .profiles
                .as_ref()
                .and_then(|profiles| profiles.get(profile - 1))
                .is_some_and(Option::is_none)
        })
    };
    errors.retain(|error| !old.errors.contains(error) && !skipped(error));
    if errors.is_empty() {
        Ok(vec![])
    } else {
        let locale = Locale::current();
        let messages: Vec<_> = errors.iter().map(|error| error.message(locale)).collect();
        Err(messages.join("\n"))
    }
}

fn read_error(error: impl std::fmt::Display) -> String {
    message::settings_read_failed(Locale::current(), error)
}

fn save_error(error: impl std::fmt::Display) -> String {
    message::settings_save_failed(Locale::current(), error)
}

fn present<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

impl Watcher {
    fn reading(&self, source: &str) -> Reading {
        match source.trim_start_matches('\u{feff}').parse() {
            Ok(table) => Reading {
                table,
                settings: settings::parse(source),
                error: None,
            },
            Err(_) => Reading {
                table: Table::new(),
                settings: Settings::default(),
                error: Some(
                    self.preview(source)
                        .errors
                        .iter()
                        .map(|error| error.message(Locale::current()))
                        .collect(),
                ),
            },
        }
    }

    /// The present state of the file, also while an editor is writing it.
    fn look(&self) -> Reading {
        match present(fs::read_to_string(&self.path)) {
            Ok(text) => self.reading(&text.unwrap_or_else(settings::template)),
            Err(e) => Reading {
                table: Table::new(),
                settings: Settings::default(),
                error: Some(read_error(e)),
            },
        }
    }

    pub fn form(&self, ai: &Service) -> Form {
        self.look().form(ai)
    }

    pub fn save(&mut self, ai: &Service, change: &Change) -> Result<Outcome, String> {
        self.save_with(ai, change, &mut || ())
    }

    fn save_with(
        &mut self,
        ai: &Service,
        change: &Change,
        before_replacing: &mut dyn FnMut(),
    ) -> Result<Outcome, String> {
        let mut touched = BTreeSet::new();
        for key in change.values.keys() {
            if !KEYS.contains(&key.as_str()) && action(key).is_none() {
                return Err(invalid(key));
            }
            touched.insert(group(key));
        }
        if change.profiles.is_some() {
            touched.insert("profiles");
        }
        let edits = !touched.is_empty();
        if change.ai_key.as_deref().is_some_and(|key| !key.is_empty()) {
            // The key was typed for the address on the screen, and goes to no other one.
            touched.insert("notifications.ai");
        }
        let step = if edits {
            // An editor can put a new file there at any time.
            (0..3)
                .find_map(|_| {
                    self.attempt(change, &touched, before_replacing, None)
                        .transpose()
                })
                .unwrap_or_else(|| Err(save_error(io::Error::from(ErrorKind::ResourceBusy))))?
        } else {
            let reading = self.look();
            Step {
                changed: reading.differs(change, touched),
                reading: Some(reading),
                ..Step::default()
            }
        };
        let reading = step.reading.unwrap();
        let accepted = step.changed.is_empty() && step.invalid.is_empty();
        let key_error = change
            .ai_key
            .as_ref()
            .filter(|_| accepted)
            .and_then(|key| reading.store_key(ai, key).err().map(LocalizedText::from));
        Ok(Outcome {
            form: reading.form(ai),
            saved: step.saved.then(|| self.settings()),
            changed: step.changed,
            invalid: step.invalid,
            key_error,
        })
    }

    /// None if another program exchanged the file in the meantime.
    fn attempt(
        &mut self,
        change: &Change,
        touched: &BTreeSet<&'static str>,
        before_replacing: &mut dyn FnMut(),
        mut approval: Option<ApprovedFile<'_>>,
    ) -> Result<Option<Step>, String> {
        let real = if let Some(approval) = &approval {
            Some(approval.path.to_path_buf())
        } else {
            // Behind a link, only the real file may be replaced.
            let real = present(fs::canonicalize(&self.path)).map_err(read_error)?;
            if real.is_none() && fs::symlink_metadata(&self.path).is_ok() {
                return Err(read_error(io::Error::from(ErrorKind::NotFound)));
            }
            real
        };
        // Until the end, nobody else can write into the file.
        let mut held: Option<File> = None;
        let mut bytes = None;
        if let Some(real) = &real {
            let mut options = File::options();
            options
                .read(true)
                .share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0);
            if approval.is_some() {
                options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
            }
            let Some(mut file) = present(options.open(real)).map_err(save_error)? else {
                return Ok(None);
            };
            let metadata = file.metadata().map_err(read_error)?;
            if metadata.permissions().readonly()
                || (approval.is_some()
                    && (!metadata.is_file()
                        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0))
            {
                return Err(save_error(io::Error::from(ErrorKind::PermissionDenied)));
            }
            let mut content = vec![];
            file.read_to_end(&mut content).map_err(read_error)?;
            bytes = Some(content);
            held = Some(file);
        }
        if approval
            .as_ref()
            .is_some_and(|approval| bytes.as_deref() != Some(approval.before))
        {
            return Ok(None);
        }
        let source = match &bytes {
            Some(bytes) => std::str::from_utf8(bytes).map_err(read_error)?.to_owned(),
            None => settings::template(),
        };
        let old = self.reading(&source);
        if let Some(error) = old.error {
            return Err(error);
        }
        let changed = old.differs(change, touched.clone());
        if !changed.is_empty() {
            return Ok(Some(Step {
                reading: Some(old),
                changed,
                ..Step::default()
            }));
        }

        let Rendered {
            reading,
            invalid,
            content,
        } = self.render(&source, &old, change)?;
        let Some(content) = content else {
            return Ok(Some(Step {
                reading: Some(old),
                invalid,
                ..Step::default()
            }));
        };
        if approval
            .as_ref()
            .is_some_and(|approval| content.as_bytes() != approval.after)
        {
            return Ok(None);
        }
        let place = real.unwrap_or_else(|| self.path.clone());
        let staged =
            Staged::write(&place, content.as_bytes(), held.as_ref()).map_err(save_error)?;
        let mut file = staged.metadata().map_err(save_error)?;
        before_replacing();
        let current = if let Some(approval) = approval.as_mut() {
            if !(approval.still_authorized)() {
                return Ok(None);
            }
            agent::read_local(approval.path).ok()
        } else {
            present(fs::read(&self.path)).map_err(save_error)?
        };
        if current != bytes || approval.as_mut().is_some_and(|p| !(p.still_authorized)()) {
            return Ok(None);
        }
        if let Err(error) = staged.commit() {
            if approval.is_some() {
                return Err(save_error(error));
            }
            // WSL replaces no open file, and in a new one more users could read.
            let Some(old) = held.filter(|file| !files::has_permissions(file)) else {
                return Err(save_error(error));
            };
            drop(old);
            if let Err(error) = fs::write(&place, &content) {
                let _ = fs::write(&place, bytes.unwrap_or_default());
                return Err(save_error(error));
            }
            file = fs::metadata(&place).map_err(save_error)?;
        }
        self.adopt(reading.settings.clone(), &file);
        Ok(Some(Step {
            reading: Some(reading),
            saved: true,
            ..Step::default()
        }))
    }

    fn render(&self, source: &str, old: &Reading, change: &Change) -> Result<Rendered, String> {
        let body = source.trim_start_matches('\u{feff}');
        let mark = &source[..source.len() - body.len()];
        let windows =
            body.contains("\r\n") && body.matches("\r\n").count() == body.matches('\n').count();
        let body = body.replace("\r\n", "\n");
        let draft = edit(&body, old, change)?;
        let text = draft.text.clone();
        let new = self.reading(&text);
        if let Some(error) = &new.error {
            return Err(error.clone());
        }
        let invalid = check(draft, &old.settings, &new.settings, change)?;
        let ends = if windows { "\r\n" } else { "\n" };
        let content = (invalid.is_empty() && text != body)
            .then(|| format!("{mark}{}", text.replace('\n', ends)));
        Ok(Rendered {
            reading: new,
            invalid,
            content,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, path::Path, process::Command};

    const TEXT: &str = "[agents]\nmessages = 'group'\n";

    fn change(watcher: &Watcher, ai: &Service, value: Json) -> Change {
        let form = watcher.form(ai);
        Change {
            values: [("agents.messages".into(), value)].into(),
            stamps: form
                .stamps
                .into_iter()
                .map(|(group, stamp)| (group.into(), stamp))
                .collect(),
            ..Change::default()
        }
    }

    fn start(dir: &Path) -> (Watcher, Service) {
        fs::write(dir.join("tavluk.toml"), TEXT).unwrap();
        (Watcher::new(dir), Service::new(dir))
    }

    #[test]
    fn changing_language_preserves_existing_warnings_and_allows_an_unrelated_save() {
        // Other tests in this binary use the default locale.
        const CHILD: &str = "TAVLUK_TEST_SETTINGS_LOCALE";
        if std::env::var_os(CHILD).is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "settings_edit::tests::changing_language_preserves_existing_warnings_and_allows_an_unrelated_save",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}"
            );
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tavluk.toml");
        let source = format!(
            "{TEXT}[terminal]\nfont_size = 5\n[[profiles]]\nname = 'A'\n[[profiles]]\ncommand = 'x'\n"
        );
        fs::write(&path, source).unwrap();
        Locale::En.apply();
        let mut watcher = Watcher::new(dir.path());
        let ai = Service::new(dir.path());
        let before = watcher.settings();
        let mut change = change(&watcher, &ai, json!("off"));
        change.profiles = Some(vec![]);

        Locale::Ja.apply();
        let outcome = watcher.save(&ai, &change).unwrap();
        assert!(outcome.changed.is_empty() && outcome.invalid.is_empty());
        let saved = outcome.saved.unwrap();
        assert_eq!(saved.messages, Setting::Off);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[agents]\nmessages = \"off\"\n[terminal]\nfont_size = 5\n[[profiles]]\ncommand = 'x'\n"
        );
        assert_eq!(
            before.errors,
            [
                Diagnostic::invalid("terminal.font_size"),
                Diagnostic::skipped(2, Some("name")),
            ]
        );
        assert_eq!(
            saved.errors,
            [
                before.errors[0].clone(),
                Diagnostic::skipped(1, Some("name"))
            ]
        );
    }

    #[test]
    fn another_program_can_exchange_the_file_but_not_write_into_it_during_a_save() {
        let dir = tempfile::tempdir().unwrap();
        let (mut watcher, ai) = start(dir.path());
        let path = watcher.path.clone();
        let change = change(&watcher, &ai, json!("off"));
        let mut calls = 0;
        let outcome = watcher.save_with(&ai, &change, &mut || {
            calls += 1;
            assert!(File::options().append(true).open(&path).is_err());
            assert!(fs::write(&path, "lost").is_err());
            if calls == 1 {
                let new = dir.path().join("editor");
                fs::write(&new, format!("# new\n{TEXT}")).unwrap();
                fs::rename(new, &path).unwrap();
            }
        });
        assert!(outcome.unwrap().saved.is_some());
        assert_eq!(calls, 2);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# new\n[agents]\nmessages = \"off\"\n"
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

        fs::write(&path, TEXT).unwrap();
        let mut calls = 0;
        let error = watcher.save_with(&ai, &change, &mut || {
            calls += 1;
            let new = dir.path().join("editor");
            let mut file = File::create(&new).unwrap();
            writeln!(file, "{TEXT}# {calls}").unwrap();
            drop(file);
            fs::rename(new, &path).unwrap();
        });
        assert!(error.is_err());
        assert_eq!(calls, 3);
        assert_eq!(fs::read_to_string(&path).unwrap(), format!("{TEXT}# 3\n"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn the_messages_end_at_the_next_look_after_a_save() {
        let dir = tempfile::tempdir().unwrap();
        let (mut watcher, ai) = start(dir.path());
        let mut service = Watcher::reader(dir.path());
        assert_eq!(service.messages(), Setting::Group);
        let change = change(&watcher, &ai, json!("off"));
        watcher.save(&ai, &change).unwrap();
        assert_eq!(service.messages(), Setting::Off);
    }
}
