use crate::{
    message::Message,
    status::{Details, State, Status},
};
use serde::Serialize;
use std::collections::BTreeSet;

const MAX_SEQUENCE: usize = 4096;
const INTRO: usize = 2;
const BEL: u8 = 7;
const ESC: u8 = 27;

// Follow bytes as they leave the queue. The reader can be several batches ahead.
#[derive(Default)]
pub struct PrivateModes {
    changed: BTreeSet<u16>,
    pending: Vec<u8>,
}

impl PrivateModes {
    pub fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            match (self.pending.as_slice(), b) {
                (_, ESC) => {
                    self.pending.clear();
                    self.pending.push(ESC);
                    continue;
                }
                ([], _) => continue,
                (b"\x1b", b'c') => self.changed.clear(),
                (b"\x1b", b'[') | (b"\x1b[", b'?') => {
                    self.pending.push(b);
                    continue;
                }
                // xterm ignores parameters on a soft reset, including an explicit zero.
                ([ESC, b'[', params @ ..], b'0'..=b'9' | b';' | b':' | b'!')
                    if params.first() != Some(&b'?')
                        && params.last() != Some(&b'!')
                        && self.pending.len() < MAX_SEQUENCE =>
                {
                    self.pending.push(b);
                    continue;
                }
                // A soft reset leaves the mouse and the screen buffer as they are.
                ([ESC, b'[', .., b'!'], b'p') => {
                    self.changed.retain(|m| !matches!(m, 1 | 25 | 1004 | 2004))
                }
                ([ESC, b'[', b'?', ..], b'0'..=b'9' | b';')
                    if self.pending.len() < MAX_SEQUENCE =>
                {
                    self.pending.push(b);
                    continue;
                }
                ([ESC, b'[', b'?', params @ ..], b'h' | b'l') => {
                    for param in std::str::from_utf8(params).unwrap().split(';') {
                        let Ok(n) = param.parse::<u16>() else {
                            continue;
                        };
                        match n {
                            // xterm has one active mouse tracking protocol.
                            9 | 1000 | 1002 | 1003 => self
                                .changed
                                .retain(|m| !matches!(m, 9 | 1000 | 1002 | 1003)),
                            1 | 25 | 1004 | 1006 | 1049 | 2004 => {}
                            _ => continue,
                        }
                        // The cursor starts visible. All other tracked modes start off.
                        if (b == b'h') != (n == 25) {
                            self.changed.insert(n);
                        } else {
                            self.changed.remove(&n);
                        }
                    }
                }
                _ => {}
            }
            self.pending.clear();
        }
    }

    pub fn restore(&self) -> String {
        let mut sequence = String::new();
        for n in &self.changed {
            let op = if *n == 25 { 'l' } else { 'h' };
            sequence.push_str(&format!("\x1b[?{n}{op}"));
        }
        // A batch can end halfway through a private mode sequence.
        sequence.push_str(std::str::from_utf8(&self.pending).unwrap());
        sequence
    }
}

#[derive(Default)]
enum Mode {
    #[default]
    Plain,
    Escape,
    Osc,
    End,
    Ignore,
    IgnoreEnd,
}

#[derive(Serialize, Debug, PartialEq, Clone)]
#[serde(rename_all = "lowercase")]
pub enum Event {
    Cwd(String),
    Prompt(char),
    Notice(Message),
    #[serde(untagged)]
    State(Details),
}

#[derive(Default)]
pub struct Scanner {
    mode: Mode,
    body: Vec<u8>,
    status: Status,
    pub jobs: bool,
}

impl Scanner {
    pub fn feed(
        &mut self,
        bytes: &[u8],
        mut reply: impl FnMut(),
        mut report: impl FnMut(State),
        mut emit: impl FnMut(usize, Event),
    ) {
        use Mode::*;
        for (i, &b) in bytes.iter().enumerate() {
            let mut send = |e| emit(i + 1, e);
            self.mode = match (&self.mode, b) {
                (Osc, BEL) | (End, b'\\') => {
                    let terminator = if b == BEL { 1 } else { 2 };
                    if INTRO + self.body.len() + terminator <= MAX_SEQUENCE {
                        self.complete(&mut reply, &mut report, &mut send);
                    }
                    Plain
                }
                (Osc, ESC) => End,
                (Osc, 0x18 | 0x1a) => Plain,
                (Osc, _) => {
                    if self.body.len() < MAX_SEQUENCE - INTRO {
                        self.body.push(b);
                        Osc
                    } else {
                        Ignore
                    }
                }
                (Ignore, ESC) => IgnoreEnd,
                (Ignore, BEL | 0x18 | 0x1a) => Plain,
                (Ignore, _) => Ignore,
                (_, ESC) => Escape,
                (Escape | End | IgnoreEnd, b']') => {
                    self.body.clear();
                    Osc
                }
                (Escape | End | IgnoreEnd, b'P' | b'_' | b'^' | b'X') => Ignore,
                (Escape | End | IgnoreEnd, b'c') => {
                    let previous = self.status.state();
                    self.status.command();
                    report(State::Unknown);
                    if previous != State::Unknown {
                        send(Event::State(Details::default()));
                    }
                    Plain
                }
                _ => Plain,
            };
        }
    }

    fn complete(
        &mut self,
        reply: &mut impl FnMut(),
        report: &mut impl FnMut(State),
        emit: &mut impl FnMut(Event),
    ) {
        let previous = self.status.details();
        let body = self.body.as_slice();
        if body == b"7501;?" {
            reply();
        } else if let Some(value) = body.strip_prefix(b"7501;") {
            if let Some(state) = self.status.report(value) {
                report(state);
            }
        } else if let Some(path) = body
            .strip_prefix(b"7;")
            .or_else(|| body.strip_prefix(b"9;9;"))
        {
            if let Ok(path) = std::str::from_utf8(path) {
                emit(Event::Cwd(path.trim_matches('"').into()));
            }
        } else if let Some(text) = body.strip_prefix(b"9;") {
            // ConEmu uses numeric subcommands, including the directory report above.
            let field = text.split(|&b| b == b';').next().unwrap();
            if !field.is_empty() && field.iter().all(u8::is_ascii_digit) {
                return;
            }
            if let Ok(text) = std::str::from_utf8(text)
                && let Some(message) = Message::new("", text)
            {
                emit(Event::Notice(message));
            }
        } else if let Some(fields) = body.strip_prefix(b"777;notify;") {
            if let Ok(fields) = std::str::from_utf8(fields)
                && let Some((title, text)) = fields.split_once(';')
                && let Some(message) = Message::new(title, text)
            {
                emit(Event::Notice(message));
            }
        } else if let Some(mark) = body.strip_prefix(b"133;") {
            let mut fields = mark.split(|&b| b == b';');
            let mark = fields.next().unwrap();
            match mark {
                b"A" => {
                    for field in fields {
                        match field {
                            b"jobs=1" => self.jobs = true,
                            b"jobs=0" => self.jobs = false,
                            _ => {}
                        }
                    }
                    self.status.end(true);
                }
                b"C" => {
                    self.status.command();
                    report(State::Unknown);
                }
                b"B" | b"D" => {}
                _ => return,
            }
            emit(Event::Prompt(mark[0] as char));
        }
        let state = self.status.details();
        if state != previous {
            emit(Event::State(state));
        }
    }

    pub fn exit(&mut self) -> Option<Details> {
        let previous = self.status.details();
        self.status.end(false);
        let state = self.status.details();
        (state != previous).then_some(state)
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
    "/tests/fixtures/unit-osc.json"
)));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_reports_and_resets_are_independent_of_the_page_frames() {
        use serde_json::json;
        let mut scanner = Scanner::default();
        let mut reports = vec![];
        let mut frames = vec![];
        for (index, bytes) in [
            "\x1b]7501;id=sub:state=blocked\x07",
            "\x1b]7501;state=done\x07",
            "\x1b]7501;state=done\x07",
            "\x1b]7501;state=working:id=other\x07",
            "\x1b]7501;state=error:msg=AA\x07",
            "\x1b]7501;state=clear:id=other\x07",
            "\x1b]7501;state=clear\x07",
            "\x1b]7501;state=clear\x07",
            "\x1b]133;C\x07",
            "\x1bc",
            "\x1b]7501;state=working\x07",
            "\x1bc",
        ]
        .into_iter()
        .enumerate()
        {
            for byte in bytes.bytes() {
                scanner.feed(
                    &[byte],
                    || panic!(),
                    |state| reports.push(state),
                    |n, event| {
                        assert_eq!(n, 1);
                        frames.push((index, serde_json::to_string(&event).unwrap()));
                    },
                );
            }
        }
        use State::*;
        assert_eq!(
            reports,
            [
                Done, Done, Unknown, Unknown, Unknown, Unknown, Working, Unknown
            ]
        );
        assert_eq!(
            frames,
            [
                (0, json!({"state":"blocked"}).to_string()),
                (6, json!({"state":"unknown"}).to_string()),
                (8, json!({"prompt":"C"}).to_string()),
                (10, json!({"state":"working"}).to_string()),
                (11, json!({"state":"unknown"}).to_string()),
            ]
        );
    }

    #[test]
    fn notices_survive_every_split_and_terminator_without_changing_state() {
        use serde_json::json;
        for end in ["\x07", "\x1b\\"] {
            let mut bytes = vec![];
            for body in [
                b"7501;state=blocked".as_slice(),
                STRINGS.get("osc9_message").as_bytes(),
                b"9;12 cats",
                STRINGS.get("osc777_notification").as_bytes(),
                STRINGS.get("osc777_title_only").as_bytes(),
                STRINGS.get("osc9_directory").as_bytes(),
                b"9;4;1;50",
                b"9;12",
                b"9;",
                b"9;\xff",
                b"777;notify;;",
                b"777;notify;title",
                b"777;notify;\xff;text",
                b"777;notify;title;\xff",
                b"777;other;title;text",
            ] {
                bytes.extend(b"\x1b]");
                bytes.extend(body);
                bytes.extend(end.as_bytes());
            }
            for i in 0..=bytes.len() {
                let mut scanner = Scanner::default();
                let mut events = vec![];
                for part in [&bytes[..i], &bytes[i..]] {
                    scanner.feed(part, || panic!(), |_| {}, |_, event| events.push(event));
                }
                assert_eq!(scanner.status.state(), State::Blocked);
                assert_eq!(
                    serde_json::to_value(events).unwrap(),
                    json!([
                        {"state":"blocked"},
                        {"notice":{"text":STRINGS.get("osc9_body")}},
                        {"notice":{"text":"12 cats"}},
                        {"notice":{"title":STRINGS.get("osc777_title"),"text":STRINGS.get("osc777_body")}},
                        {"notice":{"text":STRINGS.get("osc777_title_only_text")}},
                        {"cwd":STRINGS.get("reported_directory")}
                    ])
                );
            }
        }
    }

    #[test]
    fn private_modes_survive_every_split_and_reset_to_defaults() {
        let bytes = b"\x1b[?25l\x1b[?1;1000;1002;1003;1004;1006;1049;2004;9999h";
        for i in 0..=bytes.len() {
            let mut modes = PrivateModes::default();
            modes.feed(&bytes[..i]);
            let mut restored = PrivateModes::default();
            restored.feed(modes.restore().as_bytes());
            restored.feed(&bytes[i..]);
            assert_eq!(
                restored.restore(),
                "\x1b[?1h\x1b[?25l\x1b[?1003h\x1b[?1004h\x1b[?1006h\x1b[?1049h\x1b[?2004h"
            );
            restored.feed(b"\x1b[?25h\x1b[?1;1000;1004;1006;1049;2004l");
            assert_eq!(restored.restore(), "");
            restored.feed(b"\x1b[?1002;2004h\x1bc");
            assert_eq!(restored.restore(), "");
        }
        for reset in [b"\x1b[!p".as_slice(), b"\x1b[0!p", b"\x1b[1;0!p"] {
            let bytes = [b"\x1b[?25l\x1b[?1;9;1004;1006;1049;2004h".as_slice(), reset].concat();
            for i in 0..=bytes.len() {
                let mut modes = PrivateModes::default();
                modes.feed(&bytes[..i]);
                let mut restored = PrivateModes::default();
                restored.feed(modes.restore().as_bytes());
                restored.feed(&bytes[i..]);
                assert_eq!(restored.restore(), "\x1b[?9h\x1b[?1006h\x1b[?1049h");
            }
        }
        let mut modes = PrivateModes::default();
        modes.feed(b"\x1b[?2004h\x1b[?0!p\x1b[0m\x1b[!!p");
        assert_eq!(modes.restore(), "\x1b[?2004h");
    }

    #[test]
    fn every_split_and_terminator_preserve_bytes_and_events() {
        let input = STRINGS.get("mixed_stream").as_bytes();
        for i in 0..=input.len() {
            let mut s = Scanner::default();
            let mut replies = 0;
            let mut events = vec![];
            let mut raw = vec![];
            for part in [&input[..i], &input[i..]] {
                s.feed(part, || replies += 1, |_| {}, |_, e| events.push(e));
                raw.extend_from_slice(part);
            }
            assert_eq!(replies, 1);
            assert_eq!(raw, input);
            assert_eq!(
                events,
                [
                    Event::State(State::Done.into()),
                    Event::Prompt('A'),
                    Event::Prompt('C'),
                    Event::State(State::Unknown.into()),
                    Event::Cwd("file:///a%20b".into()),
                    Event::Cwd(STRINGS.get("reported_directory").into()),
                    Event::State(State::Blocked.into()),
                    Event::State(State::Unknown.into())
                ]
            );
        }
    }

    #[test]
    fn only_explicit_job_reports_change_the_job_state_at_every_split() {
        for (mark, before, after) in [
            ("\x1b]133;A;jobs=1\x1b\\", false, true),
            ("\x1b]133;A\x07", true, true),
            ("\x1b]133;A\x07", false, false),
            ("\x1b]133;A;jobs=0\x1b\\", true, false),
        ] {
            for i in 0..=mark.len() {
                let mut scanner = Scanner {
                    jobs: before,
                    ..Scanner::default()
                };
                let mut events = vec![];
                for part in [&mark.as_bytes()[..i], &mark.as_bytes()[i..]] {
                    scanner.feed(part, || panic!(), |_| {}, |_, e| events.push(e));
                }
                assert_eq!(scanner.jobs, after);
                assert_eq!(
                    events,
                    [Event::Prompt('A'), Event::State(State::Shell.into())]
                );
            }
        }
    }

    #[test]
    fn kind_or_message_alone_changes_the_event() {
        let mut scanner = Scanner::default();
        let mut events = vec![];
        for fields in [
            "kind=auth",
            "kind=question",
            "kind=question:msg=YQ",
            "kind=question:msg=YQ",
        ] {
            scanner.feed(
                format!("\x1b]7501;state=blocked:{fields}\x07").as_bytes(),
                || panic!(),
                |_| {},
                |_, e| events.push(serde_json::to_value(e).unwrap()),
            );
        }
        assert_eq!(
            events,
            [
                serde_json::json!({"state":"blocked", "kind":"auth"}),
                serde_json::json!({"state":"blocked", "kind":"question"}),
                serde_json::json!({"state":"blocked", "kind":"question", "msg":"a"}),
            ]
        );
    }

    #[test]
    fn unterminated_and_oversized_strings_are_bounded() {
        let mut s = Scanner::default();
        let mut events = vec![];
        for n in [1_000_000, MAX_SEQUENCE + 1, MAX_SEQUENCE] {
            let mut seq = b"\x1b]7501;state=done:x=".to_vec();
            seq.resize(n - 2, b'x');
            seq.extend(b"\x1b\\");
            for b in seq {
                s.feed(&[b], || panic!(), |_| {}, |_, e| events.push(e));
                assert!(s.body.len() <= MAX_SEQUENCE);
            }
            assert_eq!(events.len(), usize::from(n == MAX_SEQUENCE));
        }
        assert_eq!(s.exit(), None);
        assert_eq!(s.status.state(), State::Done);
    }
}
