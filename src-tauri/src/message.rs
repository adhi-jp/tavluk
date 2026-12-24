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
    truncate(value.trim(), limit)
}

fn truncate(value: &str, limit: usize) -> String {
    let mut chars = value.chars();
    let mut line: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        line.pop();
        line.push('…');
    }
    line
}

impl Message {
    pub(crate) fn into_text(self) -> String {
        self.text
    }

    pub fn answer(text: &str) -> Option<Self> {
        let text = text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace(|c: char| c != '\n' && c.is_control(), " ");
        (!text.trim().is_empty()).then(|| Self {
            title: String::new(),
            text: truncate(&text, 4000),
            answer: true,
        })
    }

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
    fn answers_keep_lines_and_replace_other_controls() {
        let answer = Message::answer("  A\r\nB\rC\nD\tE\0F\u{7f}G\u{80}H").unwrap();
        assert_eq!(answer.text, "  A\nB\nC\nD E F G H");
        assert_eq!(Message::answer(" \r\n\0"), None);
        let exact = "犬".repeat(4000);
        assert_eq!(Message::answer(&exact).unwrap().text, exact);
        assert_eq!(
            Message::answer(&(exact + "猫")).unwrap().text,
            "犬".repeat(3999) + "…"
        );
    }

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
