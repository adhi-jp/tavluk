use crate::{
    files::{Preservation, preserve_file},
    language::{
        Locale, LocalizedText, Text,
        fixed::{agents, fonts},
        text,
    },
    messages::Setting,
    shell::{self, Profile},
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};
use toml::Value;

mod links;

pub(crate) const SOUND_VOLUME_RANGE: std::ops::RangeInclusive<i64> = 0..=100;

const FONTS: [&str; 6] = [
    fonts::CASCADIA_MONO,
    fonts::CONSOLAS,
    fonts::BIZ_UDGOTHIC,
    fonts::MS_GOTHIC,
    fonts::SEGOE_UI_EMOJI,
    fonts::MONOSPACE,
];
// In a Japanese font, a backslash looks like a yen sign.
const APP_FONTS: [&str; 3] = [fonts::SEGOE_UI, fonts::YU_GOTHIC_UI, fonts::SANS_SERIF];

/// The page around the terminals.
#[derive(Serialize, Debug, Clone)]
pub struct App {
    pub font_families: Vec<String>,
}

#[derive(Serialize, Debug, Clone)]
pub struct Terminal {
    pub scrollback: u32,
    pub font_size: u32,
    pub line_height: f64,
    pub font_families: Vec<String>,
}

/// What a new tab opens and runs. The page fills in what is missing.
#[derive(Serialize, Debug, Clone, Default)]
pub struct Preset {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}

#[derive(Serialize, Debug, Clone, Default)]
pub struct Sounds {
    pub question: bool,
    pub blocked: bool,
    pub done: bool,
    pub error: bool,
    pub message: bool,
}

#[derive(Serialize, Debug, Clone)]
pub struct Settings {
    pub app: App,
    pub terminal: Terminal,
    pub new_tab: Profile,
    pub profiles: Vec<Preset>,
    pub keys: BTreeMap<String, Vec<String>>,
    pub links: BTreeMap<String, Vec<String>>,
    pub link_extensions: BTreeMap<String, Vec<String>>,
    pub codex_link_paths: bool,
    pub enabled: bool,
    pub agent_text: bool,
    pub sounds: Sounds,
    pub sound_volume: u8,
    #[serde(skip)]
    pub messages: Setting,
    #[serde(skip)]
    pub auto_send: bool,
    #[serde(skip)]
    pub early_messages: bool,
    #[serde(skip)]
    pub claude_scroll_speed: u8,
    #[serde(skip)]
    pub codex_scroll_speed: u8,
    pub agent_settings: bool,
    pub agent_replies: bool,
    pub codex_questions: bool,
    pub auto_update: bool,
    #[serde(serialize_with = "ai_for_page")]
    pub ai: Option<Ai>,
    pub errors: Vec<Diagnostic>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic(DiagnosticKind);

#[derive(Clone, Debug, PartialEq, Eq)]
enum DiagnosticKind {
    Invalid(String),
    Skipped {
        profile: usize,
        field: Option<String>,
    },
    KeyEnvRequired,
    KeyCommandRequired,
    OneKeySource,
    Syntax {
        line: usize,
        reason: String,
        retained: bool,
    },
    Create(String),
    Read(String),
    Preserve {
        path: PathBuf,
        reason: String,
        outcome: Preservation,
    },
}

impl Diagnostic {
    pub(crate) fn invalid(key: &str) -> Self {
        Self(DiagnosticKind::Invalid(key.into()))
    }

    pub(crate) fn skipped(profile: usize, field: Option<&str>) -> Self {
        Self(DiagnosticKind::Skipped {
            profile,
            field: field.map(String::from),
        })
    }

    pub(crate) fn skipped_profile(&self) -> Option<usize> {
        match &self.0 {
            DiagnosticKind::Skipped { profile, .. } => Some(*profile),
            _ => None,
        }
    }

    pub fn message(&self, locale: Locale) -> String {
        match &self.0 {
            DiagnosticKind::Invalid(key) => text::settings_invalid(locale, key),
            DiagnosticKind::Skipped { profile, field } => {
                let mut key = format!("profiles[{profile}]");
                if let Some(field) = field {
                    key.push('.');
                    key.push_str(field);
                }
                text::settings_profile_invalid(locale, &key)
            }
            DiagnosticKind::KeyEnvRequired => Text::SettingsKeyEnvRequired.in_locale(locale).into(),
            DiagnosticKind::KeyCommandRequired => {
                Text::SettingsKeyCommandRequired.in_locale(locale).into()
            }
            DiagnosticKind::OneKeySource => Text::SettingsOneKeySource.in_locale(locale).into(),
            DiagnosticKind::Syntax {
                line,
                reason,
                retained,
            } => {
                let action = if *retained {
                    Text::SettingsRetained
                } else {
                    Text::SettingsDefaults
                };
                text::settings_parse_failed(locale, *line, reason, action.in_locale(locale))
            }
            DiagnosticKind::Create(reason) => text::settings_create_failed(locale, reason),
            DiagnosticKind::Read(reason) => text::settings_read_failed(locale, reason),
            DiagnosticKind::Preserve {
                path,
                reason,
                outcome,
            } => outcome.message(locale, path, text::settings_read_failed(locale, reason)),
        }
    }
}

impl Serialize for Diagnostic {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        LocalizedText::new(|locale| self.message(locale)).serialize(serializer)
    }
}

#[derive(Debug, Clone)]
pub struct Ai {
    pub url: String,
    pub model: String,
    pub timeout: u64,
    pub options: toml::Table,
    pub key: KeySource,
}

#[derive(Debug, Clone)]
pub enum KeySource {
    Entered,
    Env(String),
    Command(Vec<String>),
}

fn ai_for_page<S: serde::Serializer>(ai: &Option<Ai>, serializer: S) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Page<'a> {
        url: &'a str,
        entered: bool,
    }
    ai.as_ref()
        .map(|ai| Page {
            url: &ai.url,
            entered: matches!(ai.key, KeySource::Entered),
        })
        .serialize(serializer)
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            app: App {
                font_families: APP_FONTS.map(String::from).into(),
            },
            terminal: Terminal {
                scrollback: 1000,
                font_size: 15,
                line_height: 1.,
                font_families: FONTS.map(String::from).into(),
            },
            new_tab: Profile {
                shell: shell::default_shell().into(),
                directory: "~".into(),
            },
            profiles: with_built_in(vec![]),
            keys: BTreeMap::new(),
            links: links::defaults(),
            link_extensions: BTreeMap::new(),
            codex_link_paths: false,
            enabled: true,
            agent_text: true,
            sounds: Sounds::default(),
            sound_volume: 40,
            messages: Setting::Off,
            auto_send: true,
            early_messages: false,
            claude_scroll_speed: 0,
            codex_scroll_speed: 0,
            agent_settings: false,
            agent_replies: false,
            codex_questions: false,
            auto_update: true,
            ai: None,
            errors: vec![],
        }
    }
}

pub fn template() -> String {
    template_for(Locale::current())
}

fn template_for(locale: Locale) -> String {
    let label = |text: Text| text.in_locale(locale);
    format!(
        r#"# {header}
[app]
# font_families = {app_fonts}

[terminal]
# scrollback = 1000
# font_size = 15
# line_height = 1.0
# font_families = {fonts}

[new_tab]
# shell = "{shell}"   # pwsh / powershell / wsl / wsl:Ubuntu
# directory = '~'   # {directory}

# [[profiles]]   # {profiles}
# name = "Web"
# command = "claude"
# shell = "wsl:Ubuntu"
# directory = '~/dev/web'

[keys]
# new_tab = "Ctrl+Shift+T"   # {keys}

[links]
# html = "tavluk"
# markdown = "tavluk"
# text = "tavluk"
# image = "tavluk"
# web = "windows"
# commit = "tavluk"
# extensions = []
# codex_paths = false

[update]
# auto = true   # {update}

[agents]
# messages = "group"   # {messages}
# auto_send = true   # {auto_send}
# early_messages = false   # {early_messages}
# claude_scroll_speed = 0   # {claude_scroll_speed}
# codex_scroll_speed = 0   # {codex_scroll_speed}
# settings = false   # {agent_settings}
# replies = false   # {agent_replies}
# codex_questions = false   # {codex_questions}

[notifications]
# enabled = true
# agent_text = true   # {agent_text}
# sound_volume = 40
# sound_question = false
# sound_blocked = false
# sound_done = false
# sound_error = false
# sound_message = false

# [notifications.ai]   # {ai}
# url = "http://127.0.0.1:11434/v1"
# model = "qwen3:8b"
# timeout = 10   # {seconds}
# options = {{ reasoning_effort = "none" }}
# api_key_env = "TAVLUK_AI_KEY"   # {key_source}
# api_key_command = ["op", "read", "op://Private/AI/credential"]
"#,
        header = label(Text::SettingsHeader),
        app_fonts = serde_json::to_string(&APP_FONTS).unwrap(),
        fonts = serde_json::to_string(&FONTS).unwrap(),
        shell = shell::default_shell(),
        directory = label(Text::SettingsDirectory),
        profiles = label(Text::SettingsProfiles),
        keys = label(Text::SettingsKeys),
        update = label(Text::SettingsUpdate),
        messages = label(Text::SettingsMessages),
        auto_send = label(Text::SettingsAutoSend),
        early_messages = label(Text::SettingsEarlyMessages),
        claude_scroll_speed = label(Text::SettingsClaudeScrollSpeed),
        codex_scroll_speed = label(Text::SettingsCodexScrollSpeed),
        agent_settings = label(Text::SettingsAgentAccess),
        agent_replies = label(Text::SettingsAgentReplies),
        codex_questions = label(Text::SettingsCodexQuestions),
        agent_text = label(Text::SettingsAgentContent),
        ai = label(Text::SettingsAi),
        seconds = label(Text::SettingsSeconds),
        key_source = label(Text::SettingsKeySource),
    )
}

pub(crate) fn invalid(key: &str) -> String {
    text::settings_invalid(Locale::current(), key)
}

pub(crate) fn agent_scroll_speed(value: i64) -> Option<u8> {
    match value {
        0 | 2 | 3 | 5 => Some(value as u8),
        _ => None,
    }
}

pub fn parse(text: &str) -> Settings {
    parse_with_previous(text, None, false).0
}

fn valid_url(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once("://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or_default();
    (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        && !host.is_empty()
        && !host.contains('@')
        && !text.contains(['\\', '?', '#'])
        && !text.chars().any(|c| c.is_control() || c.is_whitespace())
        && tauri::Url::parse(text).is_ok_and(|url| url.has_host())
}

fn key_source(table: &toml::Table, errors: &mut Vec<Diagnostic>) -> Option<KeySource> {
    let mut key = Some(KeySource::Entered);
    if let Some(value) = table.get("api_key_env") {
        key = value
            .as_str()
            .filter(|s| !s.is_empty() && !s.contains('=') && !s.contains(char::is_control))
            .map(|name| KeySource::Env(name.into()));
        if key.is_none() {
            errors.push(Diagnostic(DiagnosticKind::KeyEnvRequired));
        }
    }
    if let Some(value) = table.get("api_key_command") {
        if table.contains_key("api_key_env") {
            errors.push(Diagnostic(DiagnosticKind::OneKeySource));
            return None;
        }
        key = value
            .as_array()
            .and_then(|args| args.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
            .filter(|args| {
                args.first().is_some_and(|s| !s.is_empty())
                    && !args.iter().any(|s| s.contains('\0'))
            })
            .map(|args| KeySource::Command(args.into_iter().map(String::from).collect()));
        if key.is_none() {
            errors.push(Diagnostic(DiagnosticKind::KeyCommandRequired));
        }
    }
    key
}

pub(crate) fn ai_url(value: &Value) -> Option<String> {
    let url = value.as_str().filter(|s| valid_url(s))?;
    Some(url.trim_end_matches('/').into())
}

pub(crate) fn ai_model(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty() && !s.contains(char::is_control))
        .map(String::from)
}

pub(crate) fn ai_timeout(value: &Value) -> Option<u64> {
    let seconds = value.as_integer().filter(|n| (1..=120).contains(n))?;
    Some(seconds as u64)
}

fn parse_ai(table: &toml::Table, errors: &mut Vec<Diagnostic>) -> Option<Ai> {
    let mut url = None;
    let mut model = None;
    let mut timeout = 10;
    let mut options = toml::Table::new();
    for (name, value) in table {
        match (name.as_str(), value) {
            ("url", v) if ai_url(v).is_some() => url = ai_url(v),
            ("model", v) if ai_model(v).is_some() => model = ai_model(v),
            ("timeout", v) if ai_timeout(v).is_some() => timeout = ai_timeout(v).unwrap(),
            ("options", Value::Table(t)) => options = t.clone(),
            ("api_key_env" | "api_key_command", _) => (),
            _ => errors.push(Diagnostic::invalid(&format!("notifications.ai.{name}"))),
        }
    }
    if url.is_some() && !table.contains_key("model") {
        errors.push(Diagnostic::invalid("notifications.ai.model"));
    }
    if model.is_some() && !table.contains_key("url") {
        errors.push(Diagnostic::invalid("notifications.ai.url"));
    }
    Some(Ai {
        key: key_source(table, errors)?,
        url: url?,
        model: model?,
        timeout,
        options,
    })
}

fn font_families(value: &Value) -> Option<Vec<String>> {
    let list = value.as_array().filter(|list| !list.is_empty())?;
    list.iter()
        .map(|font| {
            font.as_str()
                .filter(|s| !s.trim().is_empty() && !s.contains(char::is_control))
                .map(|s| s.trim().into())
        })
        .collect()
}

/// The keys of an action. What they may be is up to the page.
pub(crate) fn key_texts(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::String(s) if s.is_empty() => Some(vec![]),
        Value::String(s) => Some(vec![s.clone()]),
        Value::Array(list) => list
            .iter()
            .map(|key| key.as_str().filter(|s| !s.is_empty()).map(String::from))
            .collect(),
        _ => None,
    }
}

fn fits_shell(directory: &str, shell: &str) -> bool {
    let wsl = shell.starts_with("wsl");
    directory == "~"
        || shell::below_home(directory, wsl).is_some()
        || if wsl {
            directory.starts_with('/')
        } else {
            Path::new(directory).is_absolute()
        }
}

pub(crate) const BUILT_IN_PROFILES: [(&str, &str); 2] = [
    (agents::CLAUDE_DISPLAY_NAME, "claude"),
    (agents::CODEX_DISPLAY_NAME, "codex"),
];

fn with_built_in(mut own: Vec<Preset>) -> Vec<Preset> {
    let mut all: Vec<_> = BUILT_IN_PROFILES
        .map(
            |(name, command)| match own.iter().position(|p| p.name.eq_ignore_ascii_case(name)) {
                Some(index) => own.remove(index),
                None => Preset {
                    name: name.into(),
                    command: Some(command.into()),
                    ..Preset::default()
                },
            },
        )
        .into();
    all.append(&mut own);
    all
}

pub(crate) fn parse_preset(
    profile: usize,
    value: &Value,
    new_tab: &Profile,
    errors: &mut Vec<Diagnostic>,
) -> Option<Preset> {
    let skipped = |field: Option<&str>| Diagnostic::skipped(profile, field);
    let Some(table) = value.as_table() else {
        errors.push(skipped(None));
        return None;
    };
    let before = errors.len();
    let mut preset = Preset::default();
    for (name, value) in table {
        let text = value.as_str().filter(|s| !s.contains(char::is_control));
        match (name.as_str(), text) {
            ("name", Some(s)) if !s.trim().is_empty() => preset.name = s.trim().into(),
            // The page decodes icons. A bad one never disables a launch.
            ("icon", icon) => preset.icon = icon.map(String::from),
            ("command", Some(s)) if s.trim().is_empty() => (),
            ("command", Some(s)) => preset.command = Some(s.into()),
            ("shell", Some(s)) if shell::parse_shell(s).is_some() => preset.shell = Some(s.into()),
            ("directory", Some(s)) if !s.is_empty() => preset.directory = Some(s.into()),
            _ => errors.push(skipped(Some(name))),
        }
    }
    if !table.contains_key("name") {
        errors.push(skipped(Some("name")));
    }
    if errors.len() == before
        && let Some(directory) = &preset.directory
        && !fits_shell(
            directory,
            preset.shell.get_or_insert_with(|| new_tab.shell.clone()),
        )
    {
        errors.push(skipped(Some("directory")));
    }
    (errors.len() == before).then_some(preset)
}

fn parse_with_previous(text: &str, previous: Option<&Settings>, saving: bool) -> (Settings, bool) {
    let text = text.trim_start_matches('\u{feff}');
    let table = match text.parse::<toml::Table>() {
        Ok(t) => t,
        Err(e) => {
            let mut result = previous.cloned().unwrap_or_default();
            let retained = previous.is_some();
            if !retained {
                result.auto_update = false;
            }
            // A parser excerpt could expose the AI settings to the page.
            let line = e
                .span()
                .map_or(1, |s| text[..s.start].matches('\n').count() + 1);
            result.errors = vec![Diagnostic(DiagnosticKind::Syntax {
                line,
                reason: e.message().into(),
                retained,
            })];
            return (result, false);
        }
    };
    let mut result = Settings::default();
    for (section, values) in &table {
        if section == "profiles" && values.is_array() {
            continue;
        }
        if section == "links" {
            links::parse(values, &mut result);
            continue;
        }
        let Some(values) = values.as_table().filter(|_| {
            matches!(
                section.as_str(),
                "app" | "terminal" | "new_tab" | "keys" | "notifications" | "update" | "agents"
            )
        }) else {
            result.errors.push(Diagnostic::invalid(section));
            continue;
        };
        let terminal = &mut result.terminal;
        for (name, v) in values {
            let key = format!("{section}.{name}");
            if section == "keys" {
                match key_texts(v) {
                    Some(list) => _ = result.keys.insert(name.clone(), list),
                    None => result.errors.push(Diagnostic::invalid(&key)),
                }
                continue;
            }
            let number = v.as_float().or_else(|| v.as_integer().map(|n| n as f64));
            match (key.as_str(), v) {
                ("terminal.scrollback", Value::Integer(n @ 0..=1_000_000)) => {
                    terminal.scrollback = *n as u32
                }
                ("terminal.font_size", Value::Integer(n @ 6..=96)) => {
                    terminal.font_size = *n as u32
                }
                ("terminal.line_height", _) if number.is_some_and(|n| (1.0..=3.0).contains(&n)) => {
                    terminal.line_height = number.unwrap()
                }
                ("app.font_families" | "terminal.font_families", _) => match font_families(v) {
                    Some(list) if section == "app" => result.app.font_families = list,
                    Some(list) => terminal.font_families = list,
                    None => result.errors.push(Diagnostic::invalid(&key)),
                },
                ("new_tab.shell", Value::String(s)) if shell::parse_shell(s).is_some() => {
                    result.new_tab.shell = s.clone()
                }
                ("new_tab.directory", Value::String(s))
                    if !s.is_empty() && !s.contains(char::is_control) =>
                {
                    result.new_tab.directory = s.clone()
                }
                ("notifications.enabled", Value::Boolean(b)) => result.enabled = *b,
                ("notifications.agent_text", Value::Boolean(b)) => result.agent_text = *b,
                ("notifications.sound_volume", Value::Integer(n))
                    if SOUND_VOLUME_RANGE.contains(n) =>
                {
                    result.sound_volume = *n as u8
                }
                ("notifications.sound_question", Value::Boolean(b)) => result.sounds.question = *b,
                ("notifications.sound_blocked", Value::Boolean(b)) => result.sounds.blocked = *b,
                ("notifications.sound_done", Value::Boolean(b)) => result.sounds.done = *b,
                ("notifications.sound_error", Value::Boolean(b)) => result.sounds.error = *b,
                ("notifications.sound_message", Value::Boolean(b)) => result.sounds.message = *b,
                ("agents.messages", Value::String(s)) => match s.as_str() {
                    "off" => result.messages = Setting::Off,
                    "group" => result.messages = Setting::Group,
                    "all" => result.messages = Setting::All,
                    _ => result.errors.push(Diagnostic::invalid(&key)),
                },
                ("agents.auto_send", Value::Boolean(b)) => result.auto_send = *b,
                ("agents.early_messages", Value::Boolean(b)) => result.early_messages = *b,
                ("agents.claude_scroll_speed" | "agents.codex_scroll_speed", Value::Integer(n)) => {
                    if let Some(speed) = agent_scroll_speed(*n) {
                        let speed_setting = if name == "claude_scroll_speed" {
                            &mut result.claude_scroll_speed
                        } else {
                            &mut result.codex_scroll_speed
                        };
                        *speed_setting = speed;
                    } else {
                        result.errors.push(Diagnostic::invalid(&key));
                    }
                }
                ("agents.settings", Value::Boolean(b)) => result.agent_settings = *b,
                ("agents.replies", Value::Boolean(b)) => result.agent_replies = *b,
                ("agents.codex_questions", Value::Boolean(b)) => result.codex_questions = *b,
                ("update.auto", Value::Boolean(b)) => result.auto_update = *b,
                ("notifications.ai", Value::Table(t)) => {
                    result.ai = parse_ai(t, &mut result.errors)
                }
                _ => result.errors.push(Diagnostic::invalid(&key)),
            }
        }
    }
    let p = &mut result.new_tab;
    if !fits_shell(&p.directory, &p.shell) {
        result.errors.push(Diagnostic::invalid("new_tab.directory"));
        p.directory = "~".into();
    }
    if let Some(list) = table.get("profiles").and_then(Value::as_array) {
        let own = list
            .iter()
            .zip(1..)
            .filter_map(|(value, number)| parse_preset(number, value, p, &mut result.errors));
        result.profiles = with_built_in(own.collect());
    }
    // A prefix ending on a line boundary can be valid TOML. Don't let
    // missing keys start downloads, change new agent sessions or disconnect
    // live ones. Explicit settings (especially "off") take effect at once.
    let mut retry = false;
    if let Some(old) = previous.filter(|_| saving) {
        let missing =
            |section: &str, key: &str| table.get(section).and_then(|t| t.get(key)).is_none();
        for (section, key, value, prior) in [
            ("update", "auto", &mut result.auto_update, old.auto_update),
            (
                "links",
                "codex_paths",
                &mut result.codex_link_paths,
                old.codex_link_paths,
            ),
            ("agents", "auto_send", &mut result.auto_send, old.auto_send),
            (
                "agents",
                "early_messages",
                &mut result.early_messages,
                old.early_messages,
            ),
            (
                "notifications",
                "agent_text",
                &mut result.agent_text,
                old.agent_text,
            ),
            ("notifications", "enabled", &mut result.enabled, old.enabled),
            // An open tab that loses one of these gets it back only with a new launch.
            (
                "agents",
                "settings",
                &mut result.agent_settings,
                old.agent_settings,
            ),
            (
                "agents",
                "replies",
                &mut result.agent_replies,
                old.agent_replies,
            ),
            (
                "agents",
                "codex_questions",
                &mut result.codex_questions,
                old.codex_questions,
            ),
        ] {
            if *value != prior && missing(section, key) {
                *value = prior;
                retry = true;
            }
        }
        for (name, speed, prior) in [
            (
                "claude_scroll_speed",
                &mut result.claude_scroll_speed,
                old.claude_scroll_speed,
            ),
            (
                "codex_scroll_speed",
                &mut result.codex_scroll_speed,
                old.codex_scroll_speed,
            ),
        ] {
            if *speed != prior && missing("agents", name) {
                *speed = prior;
                retry = true;
            }
        }
        if result.messages != old.messages && missing("agents", "messages") {
            result.messages = old.messages;
            retry = true;
        }
    }
    (result, retry)
}

pub struct Watcher {
    pub path: PathBuf,
    stamp: Option<(SystemTime, u64)>,
    retry_at: Option<Instant>,
    settings: Settings,
}

impl Watcher {
    pub(crate) fn reader(dir: &Path) -> Self {
        Self {
            path: dir.join("tavluk.toml"),
            stamp: None,
            retry_at: None,
            settings: Settings {
                // Wait for a complete settings file before checking for updates.
                auto_update: false,
                ..Settings::default()
            },
        }
    }

    pub(crate) fn messages(&mut self) -> Setting {
        // A file that another program holds for a moment is read at the next call.
        let _ = self.refresh();
        self.settings.messages
    }

    pub(crate) fn auto_update(&self) -> bool {
        self.settings.auto_update
    }

    pub(crate) fn auto_send(&self) -> bool {
        self.settings.auto_send
    }

    pub(crate) fn early_messages(&self) -> bool {
        self.settings.early_messages
    }

    pub(crate) fn requests(&self) -> (bool, bool, bool) {
        (
            self.settings.agent_settings,
            self.settings.agent_replies,
            self.settings.codex_questions,
        )
    }

    pub fn new(dir: &Path) -> Self {
        let mut watcher = Self::reader(dir);
        let create = |path: &Path| {
            fs::create_dir_all(dir)
                .and_then(|_| match fs::File::create_new(path) {
                    Ok(mut f) => f.write_all(template().as_bytes()),
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
                    Err(e) => Err(e),
                })
                .map_err(|e| Diagnostic(DiagnosticKind::Create(e.to_string())))
        };
        if let Err(e) = create(&watcher.path) {
            watcher.settings.auto_update = false;
            watcher.settings.errors.push(e);
        } else if let Err(error) = watcher.refresh_file() {
            let outcome = preserve_file(&watcher.path);
            if matches!(outcome, Preservation::Saved(_))
                && let Err(error) = create(&watcher.path).and_then(|_| watcher.refresh())
            {
                watcher.settings.errors.push(error);
            }
            watcher
                .settings
                .errors
                .push(Diagnostic(DiagnosticKind::Preserve {
                    path: watcher.path.clone(),
                    reason: error.to_string(),
                    outcome,
                }));
            watcher.settings.auto_update = false;
        }
        watcher
    }

    pub fn settings(&self) -> Settings {
        self.settings.clone()
    }

    pub(crate) fn current(&self) -> &Settings {
        &self.settings
    }

    /// What the settings are with this text in the file.
    pub(crate) fn preview(&self, text: &str) -> Settings {
        parse_with_previous(text, self.stamp.map(|_| &self.settings), false).0
    }

    /// Takes over a file that this program wrote as a whole, so there is no
    /// half-written state to wait for.
    pub(crate) fn adopt(&mut self, settings: Settings, file: &fs::Metadata) {
        self.stamp = file.modified().ok().map(|modified| (modified, file.len()));
        self.retry_at = None;
        self.settings = settings;
    }

    pub fn refresh(&mut self) -> Result<Option<Settings>, Diagnostic> {
        self.refresh_file()
            .map_err(|error| Diagnostic(DiagnosticKind::Read(error.to_string())))
    }

    fn refresh_file(&mut self) -> io::Result<Option<Settings>> {
        let meta = fs::metadata(&self.path)?;
        let modified = meta.modified()?;
        let stamp = Some((modified, meta.len()));
        let changed = self.stamp != stamp;
        if !changed && self.retry_at.is_none_or(|at| Instant::now() < at) {
            return Ok(None);
        }
        let text = fs::read_to_string(&self.path)?;
        // Editors can truncate before writing. The defaults would end all
        // message sessions and resume updates, even if disabled by the user.
        if text.len() as u64 != meta.len()
            || (text.is_empty()
                && modified
                    .elapsed()
                    .is_ok_and(|age| age < Duration::from_secs(1)))
        {
            return Ok(None);
        }
        // The message service checks every 500 ms. Even a deliberate
        // removal should take effect by the next check.
        const GRACE: Duration = Duration::from_millis(250);
        let saving = changed && !modified.elapsed().is_ok_and(|age| age >= GRACE);
        let (settings, retry) =
            parse_with_previous(&text, self.stamp.map(|_| &self.settings), saving);
        self.settings = settings;
        self.stamp = stamp;
        self.retry_at = retry.then(|| Instant::now() + GRACE);
        Ok(Some(self.settings()))
    }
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
    "/tests/fixtures/unit-settings.json"
)));

#[test]
fn generated_settings_localize_comments_and_keep_the_same_examples() {
    let ja = template_for(Locale::Ja);
    let en = template_for(Locale::En);
    assert!(ja.starts_with(STRINGS.get("japanese_settings_header")));
    assert!(en.starts_with(STRINGS.get("english_settings_header")));
    assert!(ja.contains(STRINGS.get("japanese_timeout_example")));
    assert!(en.contains("# timeout = 10   # Seconds"));
    let examples = |text: &str| -> Vec<String> {
        text.lines()
            .skip(1)
            .map(|line| line.split("   # ").next().unwrap().to_owned())
            .collect()
    };
    assert_eq!(examples(&ja), examples(&en));
}
