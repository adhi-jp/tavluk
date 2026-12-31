//! Resolve a write-only proposal locally. Only the approval dialog sees the result.
use super::{Denied, Refused};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    character: Option<String>,
    font: Option<String>,
    x: Option<i32>,
    y: Option<i32>,
    scale: Option<i32>,
}

fn valid_text(s: &str, limit: usize) -> bool {
    s.encode_utf16().count() <= limit && !s.chars().any(|c| {
        c.is_control() || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    })
}

fn symbol(s: &str) -> Result<String, Refused> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix("U+").or_else(|| s.strip_prefix("u+")) {
        if hex.len() > 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Denied);
        }
        let code = u32::from_str_radix(hex, 16).map_err(|_| Denied)?;
        return Ok(char::from_u32(code).ok_or(Denied)?.into());
    }
    Ok(s.into())
}

type Glyph = (String, String, i32, i32, i32);

fn previous(icon: Option<&str>) -> Result<Glyph, Refused> {
    let json = icon
        .filter(|s| s.len() <= 2048)
        .and_then(|s| s.strip_prefix("glyph:"))
        .ok_or(Denied)?;
    if let Ok((s, font)) = serde_json::from_str::<(String, String)>(json) {
        return Ok((s, font, 0, 0, 100));
    }
    serde_json::from_str(json).map_err(|_| Denied)
}

pub(crate) fn resolve(value: &Value, before: Option<&str>) -> Result<Option<String>, Refused> {
    let fields = value.as_object().ok_or(Denied)?;
    if fields.is_empty() || fields.values().any(Value::is_null) {
        return Err(Denied);
    }
    if fields.len() == 1 {
        if fields.get("clear") == Some(&Value::Bool(true)) {
            return before.map(|_| None).ok_or(Denied);
        }
        if let Some(rgba) = fields.get("rgba").and_then(Value::as_str) {
            if rgba.len() != 5464 || STANDARD.decode(rgba).map_err(|_| Denied)?.len() != 4096 {
                return Err(Denied);
            }
            return Ok(Some(format!("rgba:{rgba}")));
        }
    }
    let patch: Patch = serde_json::from_value(value.clone()).map_err(|_| Denied)?;
    let (s, font, x, y, scale) = match patch.character {
        Some(s) => (symbol(&s)?, String::new(), 0, 0, 100),
        None => previous(before)?,
    };
    let font = patch.font.as_deref().map(str::trim).unwrap_or(&font);
    let (x, y, scale) = (
        patch.x.unwrap_or(x),
        patch.y.unwrap_or(y),
        patch.scale.unwrap_or(scale),
    );
    if s.trim().is_empty()
        || !valid_text(&s, 64)
        || s.graphemes(true).count() != 1
        || !valid_text(font, 256)
        || !(-50..=50).contains(&x)
        || !(-50..=50).contains(&y)
        || !(50..=100).contains(&scale)
    {
        return Err(Denied);
    }
    let data = if (x, y, scale) == (0, 0, 100) {
        json!([s, font])
    } else {
        json!([s, font, x, y, scale])
    };
    Ok(Some(format!("glyph:{data}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proposals_use_editor_units_and_keep_unmentioned_fields() {
        let icon = resolve(
            &json!({"character":"U+EC82","font":"NF","x":-22,"y":-6,"scale":88}),
            None,
        )
        .unwrap();
        assert_eq!(
            icon.as_deref(),
            Some("glyph:[\"\u{ec82}\",\"NF\",-22,-6,88]")
        );
        let changed = resolve(&json!({"scale":50}), icon.as_deref()).unwrap();
        assert_eq!(
            changed.as_deref(),
            Some("glyph:[\"\u{ec82}\",\"NF\",-22,-6,50]")
        );
        assert_eq!(
            resolve(&json!({"clear":true}), changed.as_deref()),
            Ok(None)
        );
        let pixels = STANDARD.encode([123; 4096]);
        assert_eq!(
            resolve(&json!({"rgba":pixels}), None),
            Ok(Some(format!("rgba:{pixels}")))
        );
    }

    #[test]
    fn reject_ambiguous_invalid_or_external_artwork() {
        for bad in [
            json!({}),
            json!({"x":0}),
            json!({"clear":true}),
            json!({"character":"ab"}),
            json!({"character":"U+D800"}),
            json!({"character":"U+202E"}),
            json!({"character":"U+110000"}),
            json!({"character":"a","scale":49}),
            json!({"character":"a","x":-51}),
            json!({"character":"a","y":0.5}),
            json!({"character":"a","font":null}),
            json!({"character":"a","clear":true}),
            json!({"path":"x"}),
            json!({"url":"x"}),
            json!({"rgba":STANDARD.encode([0;4097])}),
            json!({"rgba":STANDARD.encode([0;4096]),"x":1}),
        ] {
            assert_eq!(resolve(&bad, None), Err(Denied));
        }
    }
}
