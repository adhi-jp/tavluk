use crate::language::fixed::common::ELLIPSIS;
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
        line.push_str(ELLIPSIS);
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
mod test_data {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/strings.rs"
    ));
}

#[cfg(test)]
static STRINGS: test_data::Strings = test_data::Strings::new(include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/unit-message.json"
)));

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn answers_keep_lines_and_replace_other_controls() {
        let answer = Message::answer("  A\r\nB\rC\nD\tE\0F\u{7f}G\u{80}H").unwrap();
        assert_eq!(answer.text, "  A\nB\nC\nD E F G H");
        assert_eq!(Message::answer(" \r\n\0"), None);
        let exact = STRINGS.get("full_width_sample").repeat(4000);
        assert_eq!(Message::answer(&exact).unwrap().text, exact);
        assert_eq!(
            Message::answer(&(exact + STRINGS.get("extra_character")))
                .unwrap()
                .text,
            STRINGS.get("full_width_sample").repeat(3999) + STRINGS.get("ellipsis")
        );
    }

    #[test]
    fn controls_become_spaces_and_a_lone_title_becomes_text() {
        let value = |title, text| serde_json::to_value(Message::new(title, text)).unwrap();
        assert_eq!(
            value(
                STRINGS.get("original_title"),
                "\r\n A\r\nB\u{7f}C\u{80}D \0"
            ),
            json!({"title":STRINGS.get("clean_title"), "text":"A  B C D"})
        );
        assert_eq!(
            value(STRINGS.get("padded_subject"), "\0 \n"),
            json!({"text":STRINGS.get("collapsed_subject")})
        );
        assert_eq!(
            value("\t", STRINGS.get("padded_body")),
            json!({"text":STRINGS.get("clean_body")})
        );
        assert_eq!(
            Message::new(" \r", STRINGS.get("non_ascii_whitespace")),
            None
        );
    }

    #[test]
    fn ellipses_count_toward_the_character_limits_only_when_cut() {
        let title = STRINGS.get("repeated_title_character").repeat(100);
        let text = STRINGS.get("repeated_emoji").repeat(1000);
        let exact = Message::new(&title, &text).unwrap();
        assert_eq!(exact.title, title);
        assert_eq!(exact.text, text);
        let cut = Message::new(&(title + "a"), &(text + "b")).unwrap();
        assert_eq!(
            cut.title,
            STRINGS.get("repeated_title_character").repeat(99) + STRINGS.get("ellipsis")
        );
        assert_eq!(
            cut.text,
            STRINGS.get("repeated_emoji").repeat(999) + STRINGS.get("ellipsis")
        );
    }
}
