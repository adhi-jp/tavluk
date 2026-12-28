//! A live tool call has a different lifetime from its tab, notifications and history.
//! Only the connected hook or MCP request that owns it can collect the answer.
use crate::pty::transport::Key;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows::core::GUID;

pub(super) const HOLD: Duration = Duration::from_secs(120);
const RECEIPT: Duration = Duration::from_secs(12);
const UNKNOWN: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Choice {
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Answer {
    Choice { index: usize },
    Text { text: String },
    Terminal {},
}

#[derive(Clone, Serialize)]
pub(crate) struct Card {
    pub id: String,
    pub tab: u32,
    pub generation: u32,
    pub agent: &'static str,
    pub conversation: String,
    pub question: String,
    pub options: Vec<Choice>,
    pub remaining_ms: u64,
    pub state: &'static str,
}

#[derive(Clone)]
pub(super) struct Origin {
    pub tab: Key,
    pub agent: &'static str,
    pub session: String,
    pub call: String,
    pub current: Arc<AtomicBool>,
}

enum Phase {
    Waiting,
    Reserved(Answer),
    Sent(String),
    Confirmed,
    Returned,
    Unknown,
}

struct Entry {
    origin: Origin,
    card: Card,
    until: Instant,
    phase: Phase,
}

impl Entry {
    fn waiting(&self, now: Instant) -> bool {
        self.until > now
            && matches!(self.phase, Phase::Waiting)
            && self.origin.current.load(Ordering::Acquire)
    }

    fn matches(&self, origin: &Origin) -> bool {
        self.origin.tab == origin.tab
            && self.origin.agent == origin.agent
            && self.origin.session == origin.session
            && self.origin.call == origin.call
            && Arc::ptr_eq(&self.origin.current, &origin.current)
    }

    fn answer_text<'a>(&'a self, answer: &'a Answer) -> Option<&'a str> {
        match answer {
            Answer::Choice { index } => Some(&self.card.options.get(*index)?.label),
            Answer::Text { text } if valid(text, 1000, false) => Some(text),
            _ => None,
        }
    }
}

fn valid(s: &str, limit: usize, multiline: bool) -> bool {
    !s.trim().is_empty()
        && s.chars().take(limit + 1).count() <= limit
        && s.char_indices().all(|(i, c)| match c {
            '\n' => multiline,
            '\r' => multiline && s.as_bytes().get(i + 1) == Some(&b'\n'),
            '\u{2028}' | '\u{2029}' => false,
            _ => !c.is_control(),
        })
}

#[derive(Default)]
pub(super) struct Questions(Mutex<Vec<Entry>>);

pub(super) enum Delivery {
    Wait,
    Fallback,
    Terminal,
    Answer(Answer),
}

impl Questions {
    pub fn busy(&self, key: Key) -> bool {
        self.0
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.origin.tab == key && matches!(e.phase, Phase::Waiting | Phase::Reserved(_)))
    }

    pub fn begin(&self, origin: Origin, request: &Value, now: Instant) -> Option<Card> {
        if origin.agent == "codex" && request.as_object()?.len() != 2 {
            return None;
        }
        let text = request["question"].as_str()?;
        let options: Vec<Choice> = serde_json::from_value(request.get("options")?.clone()).ok()?;
        if !origin.current.load(Ordering::Acquire)
            || !valid(text, 2000, true)
            || !(2..=4).contains(&options.len())
            || options.iter().enumerate().any(|(i, choice)| {
                !valid(&choice.label, 160, false)
                    || !choice.description.is_empty() && !valid(&choice.description, 1000, true)
                    || options[..i].iter().any(|other| other.label == choice.label)
            })
        {
            return None;
        }
        let card = Card {
            id: format!("{:032x}", GUID::new().ok()?.to_u128()),
            tab: origin.tab.id,
            generation: origin.tab.generation,
            agent: origin.agent,
            conversation: origin.session.clone(),
            question: text.to_owned(),
            options,
            remaining_ms: HOLD.as_millis() as u64,
            state: "waiting",
        };
        let mut list = self.0.lock().ok()?;
        if list.len() >= 64 || list.iter().any(|e| e.matches(&origin)) {
            return None;
        }
        list.push(Entry {
            origin,
            card: card.clone(),
            until: now + HOLD,
            phase: Phase::Waiting,
        });
        Some(card)
    }

    pub fn list(&self, now: Instant) -> Vec<Card> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| {
                let mut card = e.card.clone();
                card.state = match e.phase {
                    Phase::Waiting if e.waiting(now) => "waiting",
                    Phase::Waiting | Phase::Reserved(Answer::Terminal {}) => return None,
                    Phase::Sent(_) | Phase::Reserved(_) => "sending",
                    Phase::Confirmed => "confirmed",
                    Phase::Returned => "returned",
                    Phase::Unknown => "unknown",
                };
                card.remaining_ms = e.until.saturating_duration_since(now).as_millis() as u64;
                Some(card)
            })
            .collect()
    }

    pub fn waiting(&self, id: &str, now: Instant) -> bool {
        self.0
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.card.id == id && e.waiting(now))
    }

    pub fn reserve(&self, id: &str, answer: Answer, now: Instant) -> &'static str {
        let mut list = self.0.lock().unwrap();
        let Some(e) = list.iter_mut().find(|e| e.card.id == id) else {
            return "stale";
        };
        if !e.waiting(now) {
            return if matches!(e.phase, Phase::Unknown) {
                "unknown"
            } else {
                "stale"
            };
        }
        if !matches!(answer, Answer::Terminal {}) && e.answer_text(&answer).is_none() {
            return "invalid";
        }
        e.phase = Phase::Reserved(answer);
        "accepted"
    }

    /// Recheck the exact caller while the call is still its own. Never return
    /// an answer twice, even on a failed write.
    pub fn take(&self, id: &str, connected: bool, now: Instant) -> Delivery {
        let mut list = self.0.lock().unwrap();
        let Some(i) = list.iter().position(|e| e.card.id == id) else {
            return Delivery::Fallback;
        };
        let e = &mut list[i];
        match &e.phase {
            Phase::Sent(_) | Phase::Confirmed | Phase::Returned | Phase::Unknown => {
                return Delivery::Fallback;
            }
            _ if !connected || !e.origin.current.load(Ordering::Acquire) || now >= e.until => {
                list.remove(i);
                return Delivery::Fallback;
            }
            Phase::Waiting => return Delivery::Wait,
            Phase::Reserved(Answer::Terminal {}) => {
                list.remove(i);
                return Delivery::Terminal;
            }
            Phase::Reserved(_) => {}
        }
        let Phase::Reserved(answer) = std::mem::replace(&mut e.phase, Phase::Unknown) else {
            unreachable!()
        };
        let Some(value) = e.answer_text(&answer) else {
            list.remove(i);
            return Delivery::Fallback;
        };
        e.phase = Phase::Sent(value.to_owned());
        e.until = now + RECEIPT;
        Delivery::Answer(answer)
    }

    pub fn confirm(&self, origin: &Origin, observed: Option<&str>, now: Instant) -> bool {
        if origin.agent != "claude" {
            return false;
        }
        let mut list = self.0.lock().unwrap();
        let Some(i) = list
            .iter()
            .position(|e| e.matches(origin) && matches!(e.phase, Phase::Sent(_)))
        else {
            return false;
        };
        let e = &mut list[i];
        if matches!(&e.phase,Phase::Sent(expected) if Some(&**expected)==observed)
            && now < e.until
            && origin.current.load(Ordering::Acquire)
        {
            // The page must never infer success from disappearance alone.
            // Keep just the receipt state through a short reconnect.
            e.phase = Phase::Confirmed;
            e.until = now + RECEIPT;
        } else {
            e.phase = Phase::Unknown;
            e.until = now + UNKNOWN;
        }
        true
    }

    // A flushed tool response does not prove the model received an answer.
    pub fn returned(&self, id: &str, flushed: bool, now: Instant) -> bool {
        let mut list = self.0.lock().unwrap();
        let Some(e) = list.iter_mut().find(|e| {
            e.card.id == id && e.origin.agent == "codex" && matches!(e.phase, Phase::Sent(_))
        }) else {
            return false;
        };
        if flushed && now < e.until && e.origin.current.load(Ordering::Acquire) {
            e.phase = Phase::Returned;
            e.until = now + RECEIPT;
        } else {
            e.phase = Phase::Unknown;
            e.until = now + UNKNOWN;
        }
        true
    }

    pub fn expire(&self, now: Instant) -> bool {
        let mut list = self.0.lock().unwrap();
        let mut changed = false;
        list.retain_mut(|e| {
            if now < e.until
                && (matches!(e.phase, Phase::Unknown | Phase::Confirmed | Phase::Returned)
                    || e.origin.current.load(Ordering::Acquire))
            {
                return true;
            }
            changed = true;
            if matches!(e.phase, Phase::Sent(_)) {
                e.phase = Phase::Unknown;
                e.until = now + UNKNOWN;
                return true;
            }
            false
        });
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../../tests/fixtures/unit-questions.json")).unwrap()
    }

    fn origin() -> Origin {
        Origin {
            tab: Key {
                id: 1,
                generation: 77,
            },
            session: "a".into(),
            agent: "claude",
            call: "ask".into(),
            current: Arc::new(AtomicBool::new(true)),
        }
    }

    #[test]
    fn exact_tool_result_is_required_and_neither_surface_can_submit_twice() {
        let live = Questions::default();
        let now = Instant::now();
        let request = origin();
        let q = fixture();
        let id = live.begin(request.clone(), &q, now).unwrap().id;
        assert!(live.begin(request.clone(), &q, now).is_none());
        for bad in [
            Answer::Choice { index: 2 },
            Answer::Text { text: " ".into() },
            Answer::Text {
                text: "a\nb".into(),
            },
            Answer::Text {
                text: "x".repeat(1001),
            },
        ] {
            assert_eq!(live.reserve(&id, bad, now), "invalid");
            assert!(live.waiting(&id, now));
        }
        let answer = Answer::Choice { index: 1 };
        assert_eq!(live.reserve(&id, answer.clone(), now), "accepted");
        assert_eq!(live.reserve(&id, Answer::Terminal {}, now), "stale");
        assert!(matches!(live.take(&id,true,now),Delivery::Answer(a) if a==answer));
        assert!(matches!(live.take(&id, true, now), Delivery::Fallback));
        assert!(!live.confirm(&origin(), q["options"][1]["label"].as_str(), now));
        assert_eq!(live.list(now)[0].state, "sending");
        assert!(live.confirm(&request, q["options"][1]["label"].as_str(), now));
        assert_eq!(live.list(now)[0].state, "confirmed");
        assert_eq!(live.reserve(&id, answer, now), "stale");
        assert!(live.expire(now + RECEIPT));
        assert!(live.list(now + RECEIPT).is_empty());
    }

    #[test]
    fn terminal_disconnect_switch_expiry_and_replacement_revoke_the_old_id() {
        let live = Questions::default();
        let now = Instant::now();
        let choice = Answer::Choice { index: 0 };
        for action in 0..4 {
            let request = origin();
            let id = live.begin(request.clone(), &fixture(), now).unwrap().id;
            let submit = if action == 0 {
                Answer::Terminal {}
            } else {
                choice.clone()
            };
            assert_eq!(live.reserve(&id, submit, now), "accepted");
            if action == 2 {
                request.current.store(false, Ordering::Release)
            }
            let time = if action == 3 { now + HOLD } else { now };
            match live.take(&id, action != 1, time) {
                Delivery::Terminal => assert_eq!(action, 0),
                Delivery::Fallback => assert_ne!(action, 0),
                _ => unreachable!(),
            }
            assert!(live.list(time).is_empty());
            let next = live.begin(origin(), &fixture(), now).unwrap().id;
            assert_ne!(next, id);
            assert_eq!(live.reserve(&id, choice.clone(), now), "stale");
            assert_eq!(live.reserve(&next, Answer::Terminal {}, now), "accepted");
            assert_eq!(live.reserve(&next, choice.clone(), now), "stale");
            assert!(matches!(live.take(&next, true, now), Delivery::Terminal));
        }
    }

    #[test]
    fn a_returned_tool_result_is_not_claude_confirmation() {
        let now = Instant::now();
        for outcome in 0..4 {
            let live = Questions::default();
            let mut request = origin();
            request.agent = "codex";
            let mut args = fixture();
            args["approval"] = true.into();
            assert!(live.begin(request.clone(), &args, now).is_none());
            let id = live.begin(request.clone(), &fixture(), now).unwrap().id;
            assert!(!live.returned(&id, true, now));
            assert_eq!(
                live.reserve(&id, Answer::Text { text: "x".into() }, now),
                "accepted"
            );
            assert!(matches!(live.take(&id, true, now), Delivery::Answer(_)));
            assert!(!live.confirm(&request, Some("x"), now));
            if outcome == 2 {
                request.current.store(false, Ordering::Release);
            }
            let time = if outcome == 3 { now + RECEIPT } else { now };
            assert!(live.returned(&id, outcome != 1, time));
            assert!(!live.returned(&id, true, time));
            request.current.store(false, Ordering::Release);
            assert!(!live.expire(time));
            let status = if outcome == 0 { "returned" } else { "unknown" };
            assert_eq!(live.list(time)[0].state, status);
            assert!(matches!(live.take(&id, true, time), Delivery::Fallback));
        }
    }

    #[test]
    fn simultaneous_activation_and_unconfirmed_delivery_fail_closed() {
        use std::thread;
        let live = Questions::default();
        let now = Instant::now();
        let request = origin();
        let id = live.begin(request.clone(), &fixture(), now).unwrap().id;
        let mut results = thread::scope(|scope| {
            let attempt = || live.reserve(&id, Answer::Text { text: "x".into() }, now);
            let second = scope.spawn(attempt);
            [attempt(), second.join().unwrap()]
        });
        results.sort();
        assert_eq!(results, ["accepted", "stale"]);
        assert!(matches!(live.take(&id, true, now), Delivery::Answer(_)));
        assert!(live.expire(now + RECEIPT));
        assert_eq!(live.list(now + RECEIPT)[0].state, "unknown");
        assert!(!live.confirm(&request, Some("x"), now + RECEIPT));
        assert_eq!(
            live.reserve(&id, Answer::Terminal {}, now + RECEIPT),
            "unknown"
        );
        assert!(live.expire(now + RECEIPT + UNKNOWN));
        assert!(live.list(now + RECEIPT + UNKNOWN).is_empty());
    }

    #[test]
    fn a_different_answer_cannot_be_confirmed_as_ours() {
        let live = Questions::default();
        let now = Instant::now();
        let request = origin();
        let id = live.begin(request.clone(), &fixture(), now).unwrap().id;
        assert_eq!(
            live.reserve(&id, Answer::Text { text: "x".into() }, now),
            "accepted"
        );
        assert!(matches!(live.take(&id, true, now), Delivery::Answer(_)));
        assert!(live.confirm(&request, Some("y"), now));
        assert_eq!(live.list(now)[0].state, "unknown");
        assert!(matches!(live.take(&id, true, now), Delivery::Fallback));
        assert!(serde_json::from_str::<Answer>(r#"{"type":"terminal","text":"x"}"#).is_err());
    }
}
