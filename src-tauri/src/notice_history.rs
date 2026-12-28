//! The page owns history. An Ask can disappear before the page even connects,
//! so retain its display text until a page snapshot incorporates it.
use crate::messages::Card;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::VecDeque,
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: usize = 200; // noticeLimit in notice-text.ts

#[derive(Clone, Serialize)]
pub(crate) struct Question {
    sequence: u64,
    tab: u32,
    generation: u32,
    id: String,
    name: Option<String>,
    text: String,
    time: u64,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct History {
    notices: Value,
    pending_questions: VecDeque<Question>,
    question_through: u64,
    #[serde(skip)]
    sequence: u64,
    #[serde(skip)]
    pub retained_tab: u32,
}

impl History {
    pub fn record(&mut self, card: &Card, name: Option<String>, agent_text: bool) -> u64 {
        self.sequence += 1;
        self.retained_tab = self.retained_tab.max(card.tab);
        if self.pending_questions.len() == LIMIT {
            self.pending_questions.pop_front();
        }
        self.pending_questions.push_back(Question {
            sequence: self.sequence,
            tab: card.tab,
            generation: card.generation,
            id: card.id.clone(),
            name,
            text: if agent_text {
                card.question.clone()
            } else {
                String::new()
            },
            time: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
        });
        self.sequence
    }

    pub fn after(&self, sequence: u64) -> Vec<Question> {
        self.pending_questions
            .iter()
            .filter(|q| q.sequence > sequence)
            .cloned()
            .collect()
    }

    pub fn keep(&mut self, list: Value, through: u64) {
        if through < self.question_through || through > self.sequence {
            return;
        }
        self.notices = list;
        self.question_through = through;
        self.pending_questions.retain(|q| q.sequence > through);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ask(id: u32) -> Card {
        Card {
            id: id.to_string(),
            tab: id,
            generation: 3,
            agent: "codex",
            conversation: "c".into(),
            question: "Q".into(),
            options: vec![],
            remaining_ms: 120_000,
            state: "waiting",
        }
    }

    #[test]
    fn a_slow_snapshot_only_releases_questions_it_incorporated() {
        let mut history = History::default();
        let first = history.record(&ask(47), Some("A".into()), true);
        let second = history.record(&ask(2), None, true);
        history.keep(json!([1]), first);
        let mut snapshot = serde_json::to_value(&history).unwrap();
        assert!(snapshot["pendingQuestions"][0]["time"].take().is_u64());
        assert_eq!(
            snapshot,
            json!({
                "notices": [1], "questionThrough": 1, "pendingQuestions": [{
                    "id": "2", "tab": 2, "generation": 3, "text": "Q",
                    "time": null, "name": null, "sequence": 2
                }]
            })
        );
        assert_eq!(history.retained_tab, 47);
        history.keep(json!([2, 1]), second);
        history.keep(json!([1]), first);
        assert!(history.after(0).is_empty());
        assert_eq!(history.notices, json!([2, 1]));
    }

    #[test]
    fn a_hidden_question_never_acquires_text_from_later_receipts() {
        let mut history = History::default();
        history.record(&ask(2), None, false);
        history.record(&ask(3), None, true);

        let records = serde_json::to_value(history.after(0)).unwrap();
        assert_eq!(records[0]["text"], "");
        assert_eq!(records[1]["text"], "Q");
    }

    #[test]
    fn an_overflow_keeps_the_latest_questions_and_their_sequence() {
        let mut history = History::default();
        for id in 1..=201 {
            history.record(&ask(id), None, true);
        }
        let pending = history.after(0);
        assert_eq!(pending.len(), 200);
        assert_eq!(pending[0].sequence, 2);
        assert_eq!(history.after(200)[0].sequence, 201);
        history.keep(json!([]), 1);
        assert_eq!(history.after(0).len(), 200);
        history.keep(json!([]), 201);
        assert!(history.after(0).is_empty());
    }
}
