//! Optional in-turn notices are hints to read the inbox. They never start work.
//! A shell can only acquire this capability at launch, and can lose it live.
use super::{Priority, Room, State, available};
use crate::pty::transport::Key;
use std::{collections::BTreeMap, sync::Weak, time::Instant};

#[derive(Default)]
pub(super) struct Signals {
    enabled: bool,
    tabs: BTreeMap<Key, Screen>,
}

#[derive(Default)]
struct Screen {
    eligible: bool,
    turn: Option<String>,
}

impl Signals {
    pub fn configure(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.tabs.clear();
        }
    }

    pub fn open(&mut self, key: Key) {
        if self.enabled {
            self.tabs.insert(key, Screen::default());
        }
    }

    pub fn active(&self, key: &Key) -> bool {
        self.tabs.contains_key(key)
    }

    pub fn close(&mut self, key: &Key) {
        self.tabs.remove(key);
    }

    pub fn report(&mut self, key: &Key, state: State, user_work: bool) {
        let Some(tab) = self.tabs.get_mut(key) else {
            return;
        };
        if user_work || state != State::Working {
            tab.eligible = user_work;
            tab.turn = None;
        }
    }

    pub fn input(&mut self, key: &Key) {
        if let Some(tab) = self.tabs.get_mut(key) {
            // Even an unsent draft or an Esc that has not yet caused an OSC
            // transition rules out a signal for the rest of this turn.
            tab.eligible = false;
        }
    }

    fn accepts(&mut self, key: &Key, turn: &str) -> bool {
        let Some(tab) = self.tabs.get_mut(key) else {
            return false;
        };
        if !tab.eligible || turn.is_empty() || turn.len() > 128 {
            return false;
        }
        if let Some(current) = &tab.turn {
            if current != turn {
                tab.eligible = false;
            }
        } else {
            tab.turn = Some(turn.to_owned());
        }
        tab.eligible
    }
}

impl Room {
    pub(super) fn signal(
        &mut self,
        token: &str,
        pid: u32,
        thread: &str,
        turn: &str,
        started: Instant,
    ) -> Option<Priority> {
        let id = *self.links.get(&pid)?;
        let pipe = self.pipes.get(&id).and_then(Weak::upgrade)?;
        available(&pipe)?;
        let key = self.desk.key(token).ok()?;
        if !self.signals.accepts(&key, turn) {
            return None;
        }
        self.desk.signal(token, id, thread, started)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{Desk, DraftInput, Setting};

    const KEY: Key = Key {
        id: 1,
        generation: 4,
    };

    #[test]
    fn an_in_turn_signal_requires_a_new_launch_and_active_user_work() {
        let mut flags = Signals::default();
        flags.open(KEY);
        flags.configure(true);
        assert!(!flags.active(&KEY));
        flags.open(KEY);
        flags.report(&KEY, State::Idle, false);
        flags.report(&KEY, State::Working, false);
        assert!(!flags.accepts(&KEY, "a"));
        flags.report(&KEY, State::Idle, false);
        flags.input(&KEY);
        flags.report(&KEY, State::Working, true);
        assert!(flags.accepts(&KEY, "a"));
        flags.report(&KEY, State::Working, false);
        assert!(flags.accepts(&KEY, "a"));
        assert!(!flags.accepts(&KEY, "b"));
        assert!(!flags.accepts(&KEY, "a"));
        flags.configure(false);
        flags.configure(true);
        assert!(!flags.active(&KEY));
    }

    #[test]
    fn a_draft_interrupt_wait_or_automatic_wake_suppresses_the_signal() {
        let mut flags = Signals::default();
        flags.configure(true);
        flags.open(KEY);
        let now = Instant::now();
        let mut desk = Desk::default();
        desk.sweep(Setting::All, BTreeMap::new(), now);
        desk.open(KEY, "a".into(), now);
        let report = |desk: &mut Desk, flags: &mut Signals, state| {
            let user_work = desk.report_at(&KEY, state, now, [2026, 12, 26, 0, 0, 0, 0]);
            flags.report(&KEY, state, user_work);
        };
        let input = |desk: &mut Desk, flags: &mut Signals, input| {
            desk.draft_input(&KEY, input);
            flags.input(&KEY);
        };
        for action in 0..4 {
            report(&mut desk, &mut flags, State::Done);
            input(&mut desk, &mut flags, DraftInput::AcceptedEnter);
            if action == 3 {
                input(&mut desk, &mut flags, DraftInput::Edit);
            }
            report(&mut desk, &mut flags, State::Working);
            match action {
                0 => input(&mut desk, &mut flags, DraftInput::Edit),
                1 => input(&mut desk, &mut flags, DraftInput::AcceptedEnter),
                2 => {
                    report(&mut desk, &mut flags, State::Blocked);
                    input(&mut desk, &mut flags, DraftInput::AcceptedEnter);
                    report(&mut desk, &mut flags, State::Working);
                }
                _ => (),
            }
            assert!(!flags.accepts(&KEY, "a"));
        }
        flags.close(&KEY);
        assert!(!flags.active(&KEY));
    }
}
