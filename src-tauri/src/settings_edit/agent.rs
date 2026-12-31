//! Filtered settings and single-use edit reviews for a verified agent conversation.

pub(crate) mod icon;

use super::{
    ApprovedFile, Change, Own, Reading, Watcher, group, list, lookup, own_profiles, stamp,
};
use crate::{
    paths::LocalFiles,
    settings::BUILT_IN_PROFILES,
    shell::{self, Shell},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::{Path, PathBuf},
};
use windows::Win32::Globalization::{NormalizationKC, NormalizeString};

// Keep the name, order and defaults consistent with src/lib/keys.ts.
const SHORTCUTS: &[(&str, &[&str])] = &[
    ("keys.new_tab", &["Ctrl+Shift+T"]),
    ("keys.duplicate_tab", &["Ctrl+Shift+D"]),
    ("keys.close_tab", &["Ctrl+Shift+W"]),
    ("keys.next_tab", &["Ctrl+Tab"]),
    ("keys.previous_tab", &["Ctrl+Shift+Tab"]),
    ("keys.tab_1", &["Ctrl+Shift+1"]),
    ("keys.tab_2", &["Ctrl+Shift+2"]),
    ("keys.tab_3", &["Ctrl+Shift+3"]),
    ("keys.tab_4", &["Ctrl+Shift+4"]),
    ("keys.tab_5", &["Ctrl+Shift+5"]),
    ("keys.tab_6", &["Ctrl+Shift+6"]),
    ("keys.tab_7", &["Ctrl+Shift+7"]),
    ("keys.tab_8", &["Ctrl+Shift+8"]),
    ("keys.tab_9", &["Ctrl+Shift+9"]),
    ("keys.next_attention", &["Ctrl+Shift+A"]),
    ("keys.open_image", &["Ctrl+Shift+O"]),
    ("keys.search", &["Ctrl+Shift+F"]),
    ("keys.larger_text", &["Ctrl++", "Ctrl+="]),
    ("keys.smaller_text", &["Ctrl+-"]),
    ("keys.reset_text", &["Ctrl+0"]),
    ("keys.copy", &["Ctrl+Shift+C"]),
    ("keys.paste", &["Ctrl+V"]),
    ("keys.paste_text", &["Ctrl+Shift+V"]),
    ("keys.line_break", &["Shift+Enter"]),
    ("keys.rename", &["F2"]),
    ("keys.delete", &["Delete"]),
];
const FONT_FIELDS: [&str; 4] = [
    "app.font_families",
    "terminal.font_families",
    "terminal.font_size",
    "terminal.line_height",
];

/// An error with no values, file details, or indication that a protected field exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refused {
    Refused,
}
use Refused::Refused as Denied;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct Field(&'static str);

impl Field {
    pub fn parse(name: &str) -> Result<Self, Refused> {
        FONT_FIELDS
            .into_iter()
            .chain(SHORTCUTS.iter().map(|(name, _)| *name))
            .find(|&allowed| allowed == name)
            .map(Field)
            .ok_or(Denied)
    }

    fn action(self) -> Option<&'static str> {
        self.0.strip_prefix("keys.")
    }
}

pub type Projection = BTreeMap<Field, Value>;

/// Look up the effective shell locally before deciding whether WSL metadata
/// is needed. This value is never included in the agent's response.
pub(crate) fn new_tab_shell(watcher: &Watcher) -> Result<String, Refused> {
    let bytes = read_local(&local_path(watcher)?)?;
    Ok(reading(watcher, &bytes)?.settings.new_tab.shell)
}

/// The caller holds this result for consent and discloses it only to a currently
/// verified conversation that is authorized for every selected field.
pub fn project(watcher: &Watcher, scope: &[Field]) -> Result<Projection, Refused> {
    if scope.is_empty() {
        return Err(Denied);
    }
    let bytes = read_local(&local_path(watcher)?)?;
    let reading = reading(watcher, &bytes)?;
    let keys = keymap(&reading);
    scope
        .iter()
        .map(|&field| Ok((field, effective(&reading, &keys, field)?)))
        .collect()
}

pub enum Edit {
    Setting {
        field: Field,
        value: Value,
    },
    ProfileIcon {
        name: String,
        value: Value,
    },
    CreateProfile {
        icon: Option<Value>,
        name: String,
        command: Option<String>,
        shell: Option<String>,
        directory: Option<String>,
    },
}

/// The distribution list and default already known to the desktop. Preparing or
/// saving an edit never probes a distribution or starts it.
#[derive(Default)]
pub struct Shells<'a> {
    pub distributions: &'a [String],
    pub default_distribution: Option<&'a str>,
}

/// These types are for the local approval dialog. They must not be sent to the agent.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Preview {
    Setting {
        changes: Vec<ValueChange>,
        was_explicit: bool,
        will_be_explicit: bool,
    },
    Icon {
        target: &'static str,
        name: String,
        before: Option<String>,
        after: Option<String>,
    },
    Profile {
        #[serde(skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        name: String,
        shell: String,
        place: Place,
        escaped_command: Option<String>,
    },
}

#[derive(Serialize)]
pub struct ValueChange {
    pub field: Field,
    pub before: Value,
    pub after: Value,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Place {
    Home,
    ActiveTabWithFallback { fallback: Fallback },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Fallback {
    NewTab { directory: String },
    Home,
}

/// The server owns this object until local approval. Move it into save exactly
/// once, or drop it on refusal or loss of conversation identity.
pub struct PendingEdit {
    path: PathBuf,
    change: Change,
    touched: BTreeSet<&'static str>,
    before: Vec<u8>,
    after: Vec<u8>,
    preview: Preview,
    requested_shell: Option<String>,
    used_shell: Option<String>,
}

impl PendingEdit {
    pub fn preview(&self) -> &Preview {
        &self.preview
    }
}

pub fn prepare(watcher: &Watcher, edit: Edit, shells: &Shells<'_>) -> Result<PendingEdit, Refused> {
    let before = read_local(&local_path(watcher)?)?;
    let source_text = std::str::from_utf8(&before).map_err(|_| Denied)?;
    // The existing writer round-trips uniform line endings. In a mixed file,
    // it could change lines outside the approved edit.
    let crlf = source_text.matches("\r\n").count();
    if crlf != 0 && crlf != source_text.matches('\n').count() {
        return Err(Denied);
    }

    let old = reading(watcher, &before)?;
    let mut change = Change::default();
    let mut requested_shell = None;
    let mut used_shell = None;
    let mut icon_edit = None;

    let touched: BTreeSet<_> = match edit {
        Edit::Setting { field, value } => {
            if !valid_value(field, &value) {
                return Err(Denied);
            }
            change.values.insert(field.0.into(), value);
            [group(field.0)].into()
        }
        Edit::ProfileIcon { name, value } => {
            let mut profiles = own_profiles(&old.table, &old.settings);
            let target = icon_target(&old, &mut profiles, &name)?;
            let before = target.icon.clone();
            target.icon = icon::resolve(&value, before.as_deref())?;
            icon_edit = Some((target.clone(), before));
            change.profiles = Some(profiles);
            ["profiles"].into()
        }
        Edit::CreateProfile {
            icon,
            name,
            command,
            shell,
            directory,
        } => {
            requested_shell = shell;
            let target = requested_shell
                .as_deref()
                .unwrap_or(&old.settings.new_tab.shell);
            let target = fixed_shell(target, shells)?;
            used_shell = Some(target.clone());

            validate_profile(&old, &name, command.as_deref(), directory.as_deref())?;
            let mut profiles = own_profiles(&old.table, &old.settings);
            profiles.push(Own {
                from: None,
                name,
                icon: icon.map(|v| icon::resolve(&v, None)).transpose()?.flatten(),
                command,
                shell: Some(target),
                directory,
            });
            change.profiles = Some(profiles);
            ["new_tab", "profiles"].into()
        }
    };
    for &group in &touched {
        change.stamps.insert(group.into(), stamp(&old.table, group));
    }

    let rendered = watcher
        .render(source_text, &old, &change)
        .map_err(|_| Denied)?;
    let after = rendered.content.ok_or(Denied)?.into_bytes();
    let new = &rendered.reading;
    let preview = if let Some(profiles) = &change.profiles {
        if other_values(Some(&old.table), "profiles") != other_values(Some(&new.table), "profiles")
            || (icon_edit.as_ref().is_none_or(|(p, _)| p.from.is_none())
                && !preserves_text(&before, &after))
        {
            return Err(Denied);
        }
        if let Some((target, before)) = icon_edit {
            icon_preview(&target, before, &old, new)?
        } else {
            profile_preview(profiles.last().ok_or(Denied)?, &old, new)?
        }
    } else {
        let (name, value) = change.values.first_key_value().ok_or(Denied)?;
        let (section, key) = name.split_once('.').ok_or(Denied)?;
        if other_values(Some(&old.table), section) != other_values(Some(&new.table), section)
            || other_values(old.table.get(section).and_then(toml::Value::as_table), key)
                != other_values(new.table.get(section).and_then(toml::Value::as_table), key)
        {
            return Err(Denied);
        }
        setting_preview(Field::parse(name)?, value, &old, new)?
    };

    Ok(PendingEdit {
        path: watcher.path.clone(),
        change,
        touched,
        before,
        after,
        preview,
        requested_shell,
        used_shell,
    })
}

/// Call only after the local user approved this exact preview. The callback
/// must check the current authorization before work and again before replacement.
pub fn save(
    watcher: &mut Watcher,
    pending: PendingEdit,
    shells: &Shells<'_>,
    mut still_authorized: impl FnMut() -> bool,
) -> Result<(), Refused> {
    if !still_authorized() || watcher.path != pending.path {
        return Err(Denied);
    }
    let path = local_path(watcher)?;
    if read_local(&path)? != pending.before {
        return Err(Denied);
    }
    if let Some(used) = &pending.used_shell {
        let old = reading(watcher, &pending.before)?;
        let target = pending
            .requested_shell
            .as_deref()
            .unwrap_or(&old.settings.new_tab.shell);
        if fixed_shell(target, shells)? != *used {
            return Err(Denied);
        }
    }
    let approval = ApprovedFile {
        path: &path,
        before: &pending.before,
        after: &pending.after,
        still_authorized: &mut still_authorized,
    };
    let step = watcher
        .attempt(
            &pending.change,
            &pending.touched,
            &mut || (),
            Some(approval),
        )
        .map_err(|_| Denied)?
        .ok_or(Denied)?;
    if step.saved { Ok(()) } else { Err(Denied) }
}

pub(crate) fn settings_allowed(watcher: &Watcher) -> Result<(), Refused> {
    reading(watcher, &read_local(&local_path(watcher)?)?).map(|_| ())
}

fn local_path(watcher: &Watcher) -> Result<PathBuf, Refused> {
    let path = watcher.path.to_str().ok_or(Denied)?;
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    if !matches!(path.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic()) {
        return Err(Denied);
    }
    LocalFiles::new(vec![]).normalize(path).map_err(|_| Denied)
}

pub(super) fn read_local(path: &Path) -> Result<Vec<u8>, Refused> {
    let mut file = LocalFiles::new(vec![])
        .open(path, true, false)
        .map_err(|_| Denied)?;
    if !file.metadata().map_err(|_| Denied)?.is_file() {
        return Err(Denied);
    }
    let mut bytes = vec![];
    file.read_to_end(&mut bytes).map_err(|_| Denied)?;
    Ok(bytes)
}

fn reading(watcher: &Watcher, bytes: &[u8]) -> Result<Reading, Refused> {
    let text = std::str::from_utf8(bytes).map_err(|_| Denied)?;
    let reading = watcher.reading(text);
    // Do not rely solely on the background watcher's last sample. The user
    // may have disabled access since the request or the previous consent.
    if reading.error.is_some() || !reading.settings.agent_settings {
        return Err(Denied);
    }
    Ok(reading)
}

fn other_values<'a>(table: Option<&'a toml::Table>, edited: &str) -> BTreeMap<&'a str, String> {
    // A TOML NaN is unequal even to itself. Compare stable TOML spellings.
    table
        .into_iter()
        .flat_map(|table| table.iter())
        .filter(|(name, _)| name.as_str() != edited)
        .map(|(name, value)| (name.as_str(), value.to_string()))
        .collect()
}

fn preserves_text(before: &[u8], after: &[u8]) -> bool {
    let mut remaining = before;
    for byte in after {
        if remaining.first() == Some(byte) {
            remaining = &remaining[1..];
        }
    }
    remaining.is_empty()
}

fn valid_value(field: Field, value: &Value) -> bool {
    if value.is_null() {
        return true;
    }
    match field.0 {
        "app.font_families" | "terminal.font_families" => fonts(value),
        "terminal.font_size" => value.as_u64().is_some_and(|n| (6..=96).contains(&n)),
        "terminal.line_height" => value.as_f64().is_some_and(|n| (1.0..=3.0).contains(&n)),
        _ => {
            let Some(action) = field.action() else {
                return false;
            };
            let mut seen = BTreeSet::new();
            value.as_array().is_some_and(|entries| {
                entries.iter().all(|entry| {
                    entry.as_str().is_some_and(|key| {
                        !key.chars().any(invisible)
                            && normalized_shortcut(action, key).as_deref() == Some(key)
                            && seen.insert(key)
                    })
                })
            })
        }
    }
}

fn fonts(value: &Value) -> bool {
    value.as_array().is_some_and(|fonts| {
        !fonts.is_empty()
            && fonts.iter().all(|font| {
                font.as_str().is_some_and(|font| {
                    !font.is_empty()
                        && font == font.trim()
                        && !font.contains(['/', '\\', ':'])
                        && !font.chars().any(invisible)
                })
            })
    })
}

type Keymap = BTreeMap<Field, Vec<String>>;

fn effective(reading: &Reading, keys: &Keymap, field: Field) -> Result<Value, Refused> {
    let settings = &reading.settings;
    let value = match field.0 {
        "app.font_families" => json!(settings.app.font_families),
        "terminal.font_families" => json!(settings.terminal.font_families),
        "terminal.font_size" => json!(settings.terminal.font_size),
        "terminal.line_height" => json!(settings.terminal.line_height),
        _ => json!(keys.get(&field).ok_or(Denied)?),
    };
    if !valid_value(field, &value) {
        return Err(Denied);
    }
    Ok(value)
}

fn explicit_shortcuts(reading: &Reading, action: &str) -> Option<Vec<String>> {
    reading
        .settings
        .keys
        .get(action)?
        .iter()
        .map(|key| normalized_shortcut(action, key))
        .collect()
}

fn keymap(reading: &Reading) -> Keymap {
    let mut owners = BTreeSet::new();
    let mut keys = Keymap::new();
    let mut unwritten = vec![];
    for &(name, defaults) in SHORTCUTS {
        let field = Field(name);
        let action = field.action().unwrap();
        if let Some(written) = explicit_shortcuts(reading, action) {
            keys.insert(
                field,
                written
                    .into_iter()
                    .filter(|key| owners.insert(key.clone()))
                    .collect(),
            );
        } else {
            unwritten.push((field, defaults));
        }
    }
    for (field, defaults) in unwritten {
        let free = defaults
            .iter()
            .map(|key| (*key).into())
            .filter(|key: &String| owners.insert(key.clone()));
        keys.insert(field, free.collect());
    }
    keys
}

fn js_space(c: char) -> bool {
    matches!(c, '\t'..='\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | /* language:machine(ECMAScript WhiteSpace character U+3000) */ '\u{3000}' | '\u{feff}')
}

fn normalized_shortcut(action: &str, text: &str) -> Option<String> {
    let mut parts: Vec<_> = text
        .split('+')
        .map(|part| part.trim_matches(js_space))
        .collect();
    if parts.ends_with(&["", ""]) {
        parts.truncate(parts.len() - 2);
        parts.push("+");
    }
    let written = parts.pop()?;
    let mut modifiers = BTreeSet::new();
    for part in parts {
        let modifier = ["ctrl", "alt", "shift"]
            .into_iter()
            .find(|known| part.eq_ignore_ascii_case(known))?;
        if !modifiers.insert(modifier) {
            return None;
        }
    }
    let ctrl = modifiers.contains("ctrl");
    let alt = modifiers.contains("alt");
    let shift = modifiers.contains("shift");
    let fixed = [
        "Enter",
        "Tab",
        "Backspace",
        "Delete",
        "Insert",
        "Home",
        "End",
        "PageUp",
        "PageDown",
        "Up",
        "Down",
        "Left",
        "Right",
        "Space",
    ];
    let mut key = fixed
        .into_iter()
        .find(|name| written.eq_ignore_ascii_case(name))
        .map(String::from);
    let function = written
        .get(0..1)
        .is_some_and(|f| f.eq_ignore_ascii_case("f"))
        && written
            .get(1..)
            .and_then(|digits| digits.parse::<u8>().ok())
            .is_some_and(|n| (1..=24).contains(&n) && written.len() == if n < 10 { 2 } else { 3 });
    if function {
        // The spelling must match a key produced by keyName.
        let suffix = &written[1..];
        if !suffix.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        key = Some(written.to_ascii_uppercase());
    }
    let named = key.is_some();
    let key = match key {
        Some(key) => key,
        None => {
            let mut chars = written.chars();
            let c = chars.next()?;
            let uppercase = written.to_uppercase();
            let lowercase = written.to_lowercase();
            if chars.next().is_some() || (shift && !(c.is_ascii_digit() || uppercase != lowercase))
            {
                return None;
            }
            if uppercase.encode_utf16().count() == written.encode_utf16().count() {
                uppercase
            } else {
                written.into()
            }
        }
    };
    if (ctrl && !alt && !shift && key == "C")
        || !(ctrl
            || alt
            || function
            || (shift && named && key != "Space")
            || (matches!(action, "rename" | "delete")
                && matches!(key.as_str(), "Delete" | "Backspace" | "Insert")))
    {
        return None;
    }
    let mut result = String::new();
    for (present, name) in [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+")] {
        if present {
            result.push_str(name);
        }
    }
    result.push_str(&key);
    Some(result)
}

fn setting_preview(
    field: Field,
    value: &Value,
    old: &Reading,
    new: &Reading,
) -> Result<Preview, Refused> {
    let previous = keymap(old);
    let proposed = keymap(new);
    let before = effective(old, &previous, field)?;
    let after = effective(new, &proposed, field)?;
    let matches = if field.0 == "terminal.line_height" {
        after.as_f64() == value.as_f64()
    } else {
        &after == value
    };
    if !value.is_null() && !matches {
        return Err(Denied);
    }

    let was_explicit = lookup(&old.table, field.0).is_some();
    let will_be_explicit = lookup(&new.table, field.0).is_some();
    if before == after && was_explicit == will_be_explicit {
        return Err(Denied);
    }
    let mut changes = vec![ValueChange {
        field,
        before,
        after,
    }];
    if let Some(edited) = field.action() {
        let assigned = explicit_shortcuts(new, edited).unwrap_or_default();
        for (&other, keys) in &proposed {
            if other == field {
                continue;
            }
            if explicit_shortcuts(new, other.action().unwrap())
                .is_some_and(|written| written.iter().any(|key| assigned.contains(key)))
            {
                return Err(Denied);
            }
            if previous.get(&other) != Some(keys) {
                changes.push(ValueChange {
                    field: other,
                    before: effective(old, &previous, other)?,
                    after: effective(new, &proposed, other)?,
                });
            }
        }
    }
    Ok(Preview::Setting {
        changes,
        was_explicit,
        will_be_explicit,
    })
}

fn fixed_shell(value: &str, shells: &Shells<'_>) -> Result<String, Refused> {
    match shell::parse_shell(value).ok_or(Denied)? {
        (Shell::PowerShell, _) => Ok(value.into()),
        (Shell::Pwsh, _) if shell::default_shell() == "pwsh" => Ok(value.into()),
        (Shell::Wsl, distribution) => {
            let name = distribution.or(shells.default_distribution).ok_or(Denied)?;
            let installed = shells
                .distributions
                .iter()
                .find(|installed| installed.eq_ignore_ascii_case(name))
                .ok_or(Denied)?;
            let fixed = format!("wsl:{installed}");
            shell::parse_shell(&fixed).ok_or(Denied)?;
            Ok(fixed)
        }
        _ => Err(Denied),
    }
}

fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}'
            | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

fn profile_name_key(name: &str) -> Result<String, Refused> {
    let text: Vec<_> = name
        .chars()
        .filter(|&c| !invisible(c))
        .collect::<String>()
        .encode_utf16()
        .collect();
    if text.is_empty() {
        return Ok(String::new());
    }
    let estimate = unsafe { NormalizeString(NormalizationKC, &text, None) };
    if estimate <= 0 {
        return Err(Denied);
    }
    let mut output = vec![0; estimate as usize];
    let mut used = unsafe { NormalizeString(NormalizationKC, &text, Some(&mut output)) };
    if used < 0 {
        output.resize(used.unsigned_abs() as usize, 0);
        used = unsafe { NormalizeString(NormalizationKC, &text, Some(&mut output)) };
    }
    if used <= 0 {
        return Err(Denied);
    }
    let normalized = String::from_utf16(&output[..used as usize]).map_err(|_| Denied)?;
    Ok(normalized
        .to_uppercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" "))
}

fn validate_profile(
    old: &Reading,
    name: &str,
    command: Option<&str>,
    directory: Option<&str>,
) -> Result<(), Refused> {
    if name.trim() != name
        || name.chars().any(invisible)
        || directory.is_some_and(|path| path != "~")
        || command.is_some_and(|text| text.trim().is_empty() || text.contains(char::is_control))
        || old.table.get("profiles").is_some_and(|p| !p.is_array())
    {
        return Err(Denied);
    }
    let key = profile_name_key(name)?;
    if key.is_empty() {
        return Err(Denied);
    }
    let names = BUILT_IN_PROFILES.into_iter().map(|(name, _)| name).chain(
        list(&old.table)
            .iter()
            .filter_map(|profile| profile.get("name")?.as_str()),
    );
    for existing in names {
        if key == profile_name_key(existing)? {
            return Err(Denied);
        }
    }
    Ok(())
}

// Match the effective name, but count collisions even in rows skipped by the
// settings reader. An implicit built-in needs an override with its usual command.
fn icon_target<'a>(
    old: &Reading,
    profiles: &'a mut Vec<Own>,
    name: &str,
) -> Result<&'a mut Own, Refused> {
    let key = profile_name_key(name)?;
    if key.is_empty() || name.trim() != name || name.chars().any(invisible) {
        return Err(Denied);
    }
    let mut found = None;
    for (index, row) in list(&old.table).iter().enumerate() {
        let Some(raw) = row.get("name").and_then(toml::Value::as_str) else {
            continue;
        };
        if profile_name_key(raw)? == key {
            if found.is_some()
                || !raw.trim().eq_ignore_ascii_case(name)
                || row
                    .get("icon")
                    .is_some_and(|v| v.as_str().is_none_or(|s| s.contains(char::is_control)))
            {
                return Err(Denied);
            }
            found = Some(index);
        }
    }
    for (builtin, command) in BUILT_IN_PROFILES {
        if profile_name_key(builtin)? == key {
            if !builtin.eq_ignore_ascii_case(name) {
                return Err(Denied);
            }
            if found.is_none() {
                profiles.push(Own {
                    from: None,
                    name: builtin.into(),
                    command: Some(command.into()),
                    shell: None,
                    directory: None,
                    icon: None,
                });
                return profiles.last_mut().ok_or(Denied);
            }
        }
    }
    let index = found.ok_or(Denied)?;
    profiles
        .iter_mut()
        .find(|p| p.from == Some(index))
        .ok_or(Denied)
}

fn icon_preview(
    target: &Own,
    before: Option<String>,
    old: &Reading,
    new: &Reading,
) -> Result<Preview, Refused> {
    let was = list(&old.table);
    let now = list(&new.table);
    let index = target.from.unwrap_or(was.len());
    if now.len() != was.len() + usize::from(target.from.is_none())
        || was
            .iter()
            .zip(now)
            .enumerate()
            .any(|(i, (a, b))| i != index && a.to_string() != b.to_string())
    {
        return Err(Denied);
    }
    let saved = now
        .get(index)
        .and_then(toml::Value::as_table)
        .ok_or(Denied)?;
    let mut expected = if let Some(from) = target.from {
        was[from].as_table().ok_or(Denied)?.clone()
    } else {
        toml::Table::from_iter([
            ("name".into(), toml::Value::from(target.name.clone())),
            (
                "command".into(),
                toml::Value::from(target.command.clone().ok_or(Denied)?),
            ),
        ])
    };
    if let Some(icon) = &target.icon {
        expected.insert("icon".into(), icon.clone().into());
    } else {
        expected.remove("icon");
    }
    if saved != &expected {
        return Err(Denied);
    }
    Ok(Preview::Icon {
        target: "profile",
        name: target.name.trim().into(),
        before,
        after: target.icon.clone(),
    })
}

fn profile_preview(profile: &Own, old: &Reading, new: &Reading) -> Result<Preview, Refused> {
    let was = list(&old.table);
    let now = list(&new.table);
    if now.len() != was.len() + 1
        || !was
            .iter()
            .zip(now)
            .all(|(before, after)| before.to_string() == after.to_string())
    {
        return Err(Denied);
    }
    let saved = new.settings.profiles.last().ok_or(Denied)?;
    if saved.name != profile.name
        || saved.icon != profile.icon
        || saved.command != profile.command
        || saved.shell != profile.shell
        || saved.directory != profile.directory
    {
        return Err(Denied);
    }
    let shell = profile.shell.as_deref().ok_or(Denied)?;
    let default = &old.settings.new_tab;
    let same_environment = if shell.starts_with("wsl") {
        shell.eq_ignore_ascii_case(&default.shell)
    } else {
        !default.shell.starts_with("wsl")
    };
    let place = if profile.directory.is_some() {
        Place::Home
    } else {
        let fallback = if same_environment && default.directory != "~" {
            Fallback::NewTab {
                directory: default.directory.clone(),
            }
        } else {
            Fallback::Home
        };
        Place::ActiveTabWithFallback { fallback }
    };
    Ok(Preview::Profile {
        icon: profile.icon.clone(),
        name: profile.name.clone(),
        shell: shell.into(),
        place,
        escaped_command: profile.command.as_deref().map(escape_command),
    })
}

fn escape_command(command: &str) -> String {
    let mut escaped = String::from("\"");
    for c in command.chars() {
        if c == ' ' {
            escaped.push_str(r"\x20");
        } else {
            escaped.extend(c.escape_default());
        }
    }
    escaped.push('"');
    escaped
}
