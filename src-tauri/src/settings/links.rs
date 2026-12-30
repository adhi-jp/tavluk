//! A preset is one word. A custom viewer is an executable and fixed arguments.
//! The target is supplied separately at launch.
use super::{Diagnostic, Settings};
use crate::paths::LocalFiles;
use std::collections::BTreeMap;
use toml::Value;

pub(super) fn defaults() -> BTreeMap<String, Vec<String>> {
    ["html", "markdown", "text", "image", "web", "commit"]
        .into_iter()
        .map(|name| {
            let mode = if name == "web" { "windows" } else { "tavluk" };
            (name.into(), vec![mode.into()])
        })
        .collect()
}

fn preset(kind: &str, mode: &str) -> Option<Vec<String>> {
    match mode {
        "none" => (),
        "windows" if kind != "commit" => (),
        "tavluk" if kind != "web" => (),
        _ => return None,
    }
    Some(vec![mode.into()])
}

fn command(args: &[Value]) -> Option<Vec<String>> {
    const MAX_BYTES: usize = 8192;
    if args.len() > 64 {
        return None;
    }
    let exe = args.first()?.as_str()?;
    if exe.len() > MAX_BYTES || !crate::open::link_program_allowed(exe) {
        return None;
    }
    // Validate the spelling and the local drive without opening a program.
    // The launcher must recheck the file and every parent when it is used.
    LocalFiles::new(vec![]).normalize(exe).ok()?;
    let mut left = MAX_BYTES;
    args.iter()
        .map(|arg| {
            let text = arg.as_str().filter(|s| !s.contains(char::is_control))?;
            left = left.checked_sub(text.len())?;
            Some(text.to_owned())
        })
        .collect()
}

fn target(kind: &str, value: &Value) -> Option<Vec<String>> {
    match value {
        Value::String(s) => preset(kind, s),
        Value::Array(args) => command(args),
        _ => None,
    }
}

fn extensions(value: &Value) -> Option<BTreeMap<String, Vec<String>>> {
    let mut result = BTreeMap::new();
    let rows = value.as_array().filter(|rows| rows.len() <= 256)?;
    for row in rows {
        let (ext, args) = row.as_array()?.split_first()?;
        let ext = ext.as_str()?;
        if ext.is_empty()
            || !ext
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            || result.contains_key(ext)
        {
            return None;
        }
        let target = match args {
            [Value::String(mode)] => preset("text", mode).or_else(|| command(args))?,
            _ => command(args)?,
        };
        result.insert(ext.into(), target);
    }
    Some(result)
}

impl Settings {
    // A malformed override list must not send a file to a fallback application.
    pub(crate) fn link_extensions_valid(&self) -> bool {
        !self
            .errors
            .contains(&Diagnostic::invalid("links.extensions"))
            && !self.errors.contains(&Diagnostic::invalid("links"))
    }
}

pub(super) fn parse(values: &Value, settings: &mut Settings) {
    let Some(values) = values.as_table() else {
        settings.errors.push(Diagnostic::invalid("links"));
        return;
    };
    for (key, value) in values {
        match (key.as_str(), value) {
            ("codex_paths", Value::Boolean(b)) => settings.codex_link_paths = *b,
            ("extensions", _) => match extensions(value) {
                Some(map) => settings.link_extensions = map,
                None => settings
                    .errors
                    .push(Diagnostic::invalid("links.extensions")),
            },
            (kind, _) => {
                let Some(slot) = settings.links.get_mut(kind) else {
                    settings
                        .errors
                        .push(Diagnostic::invalid(&format!("links.{key}")));
                    continue;
                };
                *slot = target(kind, value).unwrap_or_else(|| {
                    settings
                        .errors
                        .push(Diagnostic::invalid(&format!("links.{key}")));
                    vec!["none".into()]
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{parse as read, template};
    use serde_json::json;

    #[test]
    fn missing_link_settings_keep_the_existing_actions() {
        for text in ["", &template()] {
            let settings = read(text);
            assert!(settings.errors.is_empty());
            assert!(!settings.codex_link_paths);
            assert!(settings.link_extensions.is_empty());
            assert!(settings.link_extensions_valid());
            assert_eq!(
                json!(settings.links),
                json!({
                    "html": ["tavluk"], "markdown": ["tavluk"], "text": ["tavluk"],
                    "image": ["tavluk"], "web": ["windows"], "commit": ["tavluk"]
                })
            );
        }
    }

    #[test]
    fn an_invalid_link_target_is_disabled_without_affecting_other_kinds() {
        for (kind, target) in [
            ("web", "'tavluk'"),
            ("commit", "'windows'"),
            ("image", "'editor.exe'"),
            ("text", "[]"),
            ("text", "['windows']"),
            ("text", r"['editor.exe']"),
            ("text", r"['C:editor.exe']"),
            ("text", r"['\\remote.invalid\folder\editor.exe']"),
            ("text", r"['C:\folder\..\editor.exe']"),
            ("text", r"['C:\editor.cmd']"),
            ("text", r"['C:\Windows\System32\cmd.exe', '/c']"),
            ("text", r"['C:\editor.exe:alt.exe']"),
            ("text", r"['C:\nul.exe']"),
            ("text", r#"['C:\editor.exe', "a\nb"]"#),
            ("text", r"['C:\editor.exe', 1]"),
        ] {
            let settings = read(&format!("[links]\nhtml = 'windows'\n{kind} = {target}"));
            assert_eq!(
                settings.errors,
                [Diagnostic::invalid(&format!("links.{kind}"))],
                "{target}"
            );
            assert_eq!(settings.links[kind], ["none"]);
            assert_eq!(settings.links["html"], ["windows"]);
        }
        let mut args = vec![Value::from(r"C:\viewer.exe")];
        args.resize(64, Value::from(""));
        assert!(command(&args).is_some());
        args.push(Value::from(""));
        assert!(command(&args).is_none());
        assert!(command(&[Value::from(r"C:\viewer.exe"), Value::from("x".repeat(8192))]).is_none());
    }

    #[test]
    fn malformed_or_duplicate_extensions_reject_the_entire_list() {
        for invalid in [
            "[]",
            "['txt']",
            "['txt', 'windows', 'extra']",
            "['md', 'none']",
            "['', 'none']",
            "['.rs', 'none']",
            "['RS', 'windows']",
            "['a/b', 'tavluk']",
            "['x', 'run.cmd']",
            "[1, 'none']",
        ] {
            let settings = read(&format!(
                "[links]\nextensions = [['md', 'windows'], {invalid}]"
            ));
            assert_eq!(
                settings.errors,
                [Diagnostic::invalid("links.extensions")],
                "{invalid}"
            );
            assert!(settings.link_extensions.is_empty());
            assert!(!settings.link_extensions_valid());
        }
    }
}
