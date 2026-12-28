use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

const RECORDS: usize = 256;
const KEY: usize = 16;
const SEGMENT: usize = 32;
const ID: usize = 128;
const DEPTH: usize = 8;
const MESSAGE: (usize, usize) = (2732, 2048);
const TITLE: (usize, usize) = (256, 192);
pub const REPLY: &[u8] =
    b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Unknown,
    Shell,
    Idle,
    Done,
    Error,
    Working,
    Blocked,
}

#[derive(Default, Debug, PartialEq, Clone, Serialize)]
pub struct Details {
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
}

impl From<State> for Details {
    fn from(state: State) -> Self {
        Self {
            state,
            ..Self::default()
        }
    }
}

#[derive(Default)]
struct Record {
    id: String,
    details: Details,
}

fn text(value: &[u8], (encoded, decoded): (usize, usize)) -> Option<String> {
    if value.len() > encoded {
        return None;
    }
    let engine = if value.ends_with(b"=") {
        &STANDARD
    } else {
        &STANDARD_NO_PAD
    };
    let bytes = engine.decode(value).ok()?;
    if bytes.len() > decoded {
        return None;
    }
    let s = String::from_utf8(bytes).ok()?;
    (!s.chars().any(char::is_control)).then_some(s)
}

fn segment(bytes: &[u8]) -> bool {
    (1..=SEGMENT).contains(&bytes.len())
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(b))
}

fn parse(body: &[u8]) -> Option<Record> {
    let mut record = Record::default();
    let mut state = None;
    for pair in body.split(|&b| b == b':') {
        let Some(eq) = pair.iter().position(|&b| b == b'=') else {
            continue;
        };
        let key = pair[..eq].trim_ascii();
        let bytes = pair[eq + 1..].trim_ascii();
        if key.len() > KEY || (key == b"app" && bytes.len() > SEGMENT) {
            return None;
        }
        if key == b"id"
            && (bytes.len() > ID
                || bytes.split(|&b| b == b'/').count() > DEPTH
                || !bytes.split(|&b| b == b'/').all(segment))
        {
            return None;
        }
        if matches!(key, b"msg" | b"title")
            && bytes.len() > if key == b"msg" { MESSAGE.0 } else { TITLE.0 }
        {
            return None;
        }
        if !bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"_.,+/=-".contains(b))
        {
            continue;
        }
        let value = std::str::from_utf8(bytes).ok()?;
        match key {
            b"state" => state = Some(value),
            b"id" => record.id = value.into(),
            b"kind" => {
                record.details.kind =
                    matches!(value, "permission" | "question" | "auth").then(|| value.into())
            }
            b"title" => {
                text(bytes, TITLE)?;
            }
            b"msg" => record.details.msg = Some(text(bytes, MESSAGE)?),
            _ => {}
        }
    }
    record.details.state = match state? {
        "idle" => State::Idle,
        "working" => State::Working,
        "blocked" => State::Blocked,
        "error" => State::Error,
        "done" => State::Done,
        "clear" => State::Unknown,
        _ => return None,
    };
    if record.details.state != State::Blocked {
        record.details.kind = None;
    }
    Some(record)
}

#[derive(Default)]
pub struct Status {
    records: VecDeque<Record>,
    prompt: bool,
}

impl Status {
    pub fn details(&self) -> Details {
        // Updated records move to the back. max_by_key takes the last equal maximum.
        self.records
            .iter()
            .max_by_key(|r| r.details.state)
            .map(|r| r.details.clone())
            .unwrap_or_else(|| {
                if self.prompt {
                    State::Shell
                } else {
                    State::Unknown
                }
                .into()
            })
    }

    pub fn state(&self) -> State {
        self.details().state
    }

    pub fn report(&mut self, body: &[u8]) -> Option<State> {
        let record = parse(body)?;
        let main = record.id.is_empty().then_some(record.details.state);
        if record.details.state == State::Unknown {
            let prefix = format!("{}/", record.id);
            self.records.retain(|r| {
                !record.id.is_empty() && r.id != record.id && !r.id.starts_with(&prefix)
            });
            return main;
        }
        if let Some(i) = self.records.iter().position(|r| r.id == record.id) {
            self.records.remove(i);
        } else if self.records.len() == RECORDS {
            self.records.pop_front();
        }
        self.records.push_back(record);
        main
    }

    pub fn command(&mut self) {
        self.prompt = false;
        self.records.clear();
    }

    pub fn end(&mut self, prompt: bool) {
        self.prompt = prompt;
        self.records
            .retain(|r| matches!(r.details.state, State::Done | State::Error));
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
    "/tests/fixtures/unit-status.json"
)));

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn priority_lifetimes_and_replacement() {
        let mut s = Status::default();
        s.report(b"state=idle:app=root");
        s.report(b"state=done:id=a:app=child");
        s.report(b"state=error:id=aa");
        s.report(b"state=working:id=a/b");
        s.report(b"id=a:state=blocked:kind=auth:progress=90:msg=44GC:title=YQ");
        assert_eq!(
            s.details(),
            Details {
                state: State::Blocked,
                kind: Some("auth".into()),
                msg: Some(STRINGS.get("child_status_message").into()),
            }
        );
        s.report(b"id=b:state=blocked:kind=question");
        assert_eq!(s.details().kind.as_deref(), Some("question"));
        assert_eq!(s.details().msg, None);
        s.report(b"id=a:state=blocked:kind=permission");
        assert_eq!(s.details().kind.as_deref(), Some("permission"));
        s.report(b"id=b:state=clear");
        s.report(b"state=done:id=a");
        assert_eq!(s.state(), State::Working);
        s.report(b"state=clear:id=a");
        assert_eq!(s.records.len(), 2);
        s.end(true);
        assert_eq!(s.state(), State::Error);
        s.command();
        assert_eq!(s.state(), State::Unknown);
        s.report(b"state=working");
        s.end(true);
        assert_eq!(s.state(), State::Shell);
        s.report(b"state=done");
        s.end(false);
        assert_eq!(s.state(), State::Done);
        s.report(b"state=clear");
        assert_eq!(s.state(), State::Unknown);
    }
    #[test]
    fn limits_are_atomic_even_when_a_key_repeats() {
        let mut s = Status::default();
        s.report(STRINGS.get("malformed_report").as_bytes());
        for field in [
            "id=".into(),
            "id=a/".into(),
            "id=a b".into(),
            "id=/a".into(),
            "id=a/b/c/d/e/f/g/h/i".into(),
            format!("id={}", "x".repeat(33)),
            format!(
                "id={}",
                "a".repeat(32) + &format!("/{}", "b".repeat(32)).repeat(3)
            ),
            format!("app={}", "a".repeat(33)),
            format!("{}=x", "k".repeat(17)),
            "msg=AA:msg=YQ".into(),
            "title=YQ==:title=YQo=".into(),
            "msg=woA=".into(),
            "title=YQ=".into(),
            "msg=/w".into(),
            "msg=Y".into(),
            "state=other".into(),
            format!("msg={}", STANDARD.encode([b'b'; 2049])),
            format!("title={}", STANDARD.encode([b'b'; 193])),
        ] {
            s.report(format!("state=blocked:{field}").as_bytes());
            assert_eq!(s.state(), State::Done, "{field}");
        }
        s.report(
            format!(
                "state=working:msg={}:title={}",
                STANDARD.encode([b'b'; 2048]),
                STANDARD.encode([b'b'; 192])
            )
            .as_bytes(),
        );
        assert_eq!(s.state(), State::Working);
    }
    #[test]
    fn least_recent_update_is_evicted() {
        let mut s = Status::default();
        for i in (0..RECORDS).chain([0, RECORDS]) {
            s.report(format!("id={i}:state=idle").as_bytes());
        }
        assert_eq!(s.records.len(), RECORDS);
        assert_eq!(s.records[0].id, "2");
    }
}
