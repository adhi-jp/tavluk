use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Message {
    #[serde(skip_serializing_if = "String::is_empty")]
    title: String,
    text: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub answer: bool,
}

fn clean(value: &str, limit: usize) -> String {
    let value = value.replace(char::is_control, " ");
    let mut chars = value.trim().chars();
    let mut line: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        line.pop();
        line.push('…');
    }
    line
}

impl Message {
    pub fn new(title: &str, text: &str) -> Option<Self> {
        let mut title = clean(title, 100);
        let mut text = clean(text, 1000);
        if text.is_empty() {
            text = std::mem::take(&mut title);
        }
        (!text.is_empty()).then_some(Self {
            title,
            text,
            answer: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn controls_become_spaces_and_a_lone_title_becomes_text() {
        let value = |title, text| serde_json::to_value(Message::new(title, text)).unwrap();
        assert_eq!(
            value("\0 猫\t犬 ", "\r\n A\r\nB\u{7f}C\u{80}D \0"),
            json!({"title":"猫 犬", "text":"A  B C D"})
        );
        assert_eq!(value(" 題 ", "\0 \n"), json!({"text":"題"}));
        assert_eq!(value("\t", " 本文 "), json!({"text":"本文"}));
        assert_eq!(Message::new(" \r", "\u{85}　"), None);
    }

    #[test]
    fn ellipses_count_toward_the_character_limits_only_when_cut() {
        let title = "猫".repeat(100);
        let text = "🐕".repeat(1000);
        let exact = Message::new(&title, &text).unwrap();
        assert_eq!(exact.title, title);
        assert_eq!(exact.text, text);
        let cut = Message::new(&(title + "a"), &(text + "b")).unwrap();
        assert_eq!(cut.title, "猫".repeat(99) + "…");
        assert_eq!(cut.text, "🐕".repeat(999) + "…");
    }
}
