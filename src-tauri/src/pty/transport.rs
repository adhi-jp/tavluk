use crate::language::Text;
use crate::profiling::{Mark, PROFILER, Stage};
use crate::{
    osc::{Event, PrivateModes},
    status::Details,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

const PAUSE: u64 = 512 * 1024;
const RESUME: u64 = 128 * 1024;
const BATCH: usize = 256 * 1024;
const HEADER: usize = 13;
const IDLE: Duration = Duration::from_secs(15);
const COLLECT: Duration = Duration::from_millis(8);
const OUTPUT: u8 = 0;
const EXIT: u8 = 1;
const EVENT: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
pub struct Key {
    pub id: u32,
    pub generation: u32,
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Total {
    pub key: Key,
    pub bytes: u64,
}

#[derive(Serialize)]
pub struct Screen {
    #[serde(flatten)]
    pub status: Details,
    pub modes: String,
    pub exited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub running: Option<bool>,
}

enum Frame {
    Output(VecDeque<u8>),
    Event(Event),
    Exit(u32),
}

#[derive(Default)]
struct Lane {
    generation: u32,
    queue: VecDeque<Frame>,
    status: Details,
    modes: PrivateModes,
    exited: bool,
    code: Option<u32>,
    cwd: Option<String>,
    running: Option<bool>,
    queued: u64,
    sent: u64,
    ack: u64,
    paused: bool,
    // First unacknowledged sample in this lane. No lane ID leaves the transport.
    probe: Option<(u64, Mark)>,
}

impl Lane {
    fn pressure(&mut self) {
        let outstanding = self.queued + self.sent - self.ack;
        if outstanding > PAUSE {
            self.paused = true;
        }
        if outstanding < RESUME {
            self.paused = false;
        }
    }

    fn output(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        self.queued += data.len() as u64;
        if let Some(Frame::Output(chunk)) = self.queue.back_mut() {
            chunk.extend(data);
        } else {
            self.queue.push_back(Frame::Output(data.to_vec().into()));
        }
    }

    fn take(&mut self, id: u32, batch: &mut Vec<u8>, output_limit: usize) -> bool {
        let Some(frame) = self.queue.front_mut() else {
            return false;
        };
        let room = BATCH - batch.len() - HEADER;
        let (kind, data) = match frame {
            Frame::Output(data) => {
                let n = data.len().min(room).min(output_limit);
                self.sent += n as u64;
                self.queued -= n as u64;
                if self.probe.is_none() {
                    self.probe = PROFILER.mark().map(|at| (self.sent, at));
                }
                PROFILER.record(Stage::Dispatch, n as u64);
                let bytes = data.drain(..n).collect::<Vec<_>>();
                self.modes.feed(&bytes);
                (OUTPUT, bytes)
            }
            Frame::Exit(code) => {
                if room < 4 {
                    return false;
                }
                self.exited = true;
                self.code = Some(*code);
                (EXIT, code.to_le_bytes().to_vec())
            }
            Frame::Event(event) => {
                let data = serde_json::to_vec(&event).unwrap();
                if data.len() > room {
                    return false;
                }
                match event {
                    Event::State(state) => self.status = state.clone(),
                    Event::Prompt('C') => self.running = Some(true),
                    Event::Prompt('A' | 'D') => self.running = Some(false),
                    Event::Prompt(_) | Event::Notice(_) => {}
                    Event::Cwd(path) => self.cwd = Some(path.clone()),
                }
                (EVENT, data)
            }
        };
        if !matches!(frame,Frame::Output(bytes) if !bytes.is_empty()) {
            self.queue.pop_front();
        }
        batch.extend(id.to_le_bytes());
        batch.extend(self.generation.to_le_bytes());
        batch.push(kind);
        batch.extend((data.len() as u32).to_le_bytes());
        batch.extend(data);
        true
    }
}

#[derive(Default)]
struct NoticePublication {
    sequence: u32,
    page_exit: bool,
    native_exit: bool,
    generation: u64,
}

impl NoticePublication {
    fn allowed(&self) -> bool {
        !self.page_exit && !self.native_exit
    }
}

#[derive(Default)]
struct Inner {
    epoch: u32,
    notices: NoticePublication,
    lanes: BTreeMap<u32, Lane>,
    turn: u32,
    last: u32,
    kept: Vec<u8>,
    last_answer: Option<Instant>,
}

impl Inner {
    fn check(&self, epoch: u32) -> Result<(), String> {
        self.check_epoch(epoch).map_err(|error| error.get().into())
    }

    fn check_epoch(&self, epoch: u32) -> Result<(), Text> {
        if self.epoch != epoch {
            Err(Text::PageOutdated)
        } else {
            Ok(())
        }
    }

    fn lane(&mut self, key: Key) -> Option<&mut Lane> {
        self.lanes
            .get_mut(&key.id)
            .filter(|l| l.generation == key.generation)
    }

    fn ack(&mut self, totals: &[Total]) {
        for t in totals {
            if let Some(lane) = self.lane(t.key)
                && t.bytes <= lane.sent
            {
                lane.ack = lane.ack.max(t.bytes);
                if let Some((through, start)) = lane.probe
                    && lane.ack >= through
                {
                    lane.probe = None;
                    PROFILER.finish(Some(start), Stage::Ack, lane.sent - lane.ack);
                }
                lane.pressure();
            }
        }
    }

    fn answer_at(&self, now: Instant, idle: Instant) -> Instant {
        if self.lanes.values().any(|l| !l.queue.is_empty()) {
            self.last_answer.map_or(now, |last| last + COLLECT)
        } else {
            idle
        }
    }

    fn batch(&mut self) -> Vec<u8> {
        self.last = self.last.wrapping_add(1);
        let mut out = self.last.to_le_bytes().to_vec();
        let ids: Vec<_> = self
            .lanes
            .range(self.turn..)
            .chain(self.lanes.range(..self.turn))
            .filter(|(_, lane)| !lane.queue.is_empty())
            .map(|(&id, _)| id)
            .collect();
        let mut first_pass = true;
        'fill: loop {
            let before = out.len();
            for (index, &id) in ids.iter().enumerate() {
                let room = BATCH - out.len();
                if room <= HEADER {
                    break 'fill;
                }
                // Give each waiting tab a share before spending the rest of the batch.
                // Recalculate after whole events and tabs that use less than their share.
                let output_limit = if first_pass {
                    (room / (ids.len() - index)).saturating_sub(HEADER).max(1)
                } else {
                    usize::MAX
                };
                let lane = self.lanes.get_mut(&id).unwrap();
                if lane.take(id, &mut out, output_limit) {
                    self.turn = id.wrapping_add(1);
                }
            }
            if before == out.len() {
                break;
            }
            first_pass = false;
        }
        self.kept = out.clone();
        self.last_answer = Some(Instant::now());
        out
    }
}

#[derive(Default)]
pub struct Transport {
    inner: Mutex<Inner>,
    changed: Condvar,
}

impl Transport {
    pub fn set_profiling(&self, epoch: u32, enabled: bool) -> Result<u32, String> {
        let mut inner = self.inner.lock().unwrap();
        inner.check(epoch)?;
        for lane in inner.lanes.values_mut() {
            lane.probe = None;
        }
        Ok(PROFILER.start(enabled))
    }

    pub fn attach(&self) -> (u32, BTreeMap<u32, Screen>) {
        let mut inner = self.inner.lock().unwrap();
        inner.epoch += 1;
        inner.notices.sequence = 0;
        inner.notices.page_exit = false;
        inner.notices.generation += 1;
        inner.kept.clear();
        inner.last = 0;
        inner.last_answer = None;
        let screens = inner
            .lanes
            .iter_mut()
            .map(|(&id, l)| {
                l.sent = 0;
                l.ack = 0;
                l.probe = None;
                l.pressure();
                (
                    id,
                    Screen {
                        status: l.status.clone(),
                        modes: l.modes.restore(),
                        exited: l.exited,
                        running: l.running,
                        cwd: l.cwd.clone(),
                        code: l.code,
                    },
                )
            })
            .collect();
        self.changed.notify_all();
        (inner.epoch, screens)
    }

    pub fn check(&self, epoch: u32) -> Result<(), String> {
        self.inner.lock().unwrap().check(epoch)
    }

    pub(crate) fn check_epoch(&self, epoch: u32) -> Result<(), Text> {
        self.inner.lock().unwrap().check_epoch(epoch)
    }

    pub(crate) fn set_page_exit(&self, epoch: u32, sequence: u32, accepted: bool) -> bool {
        let mut inner = self.inner.lock().unwrap();
        // A page can time out while the command is still waiting to run.
        if inner.epoch != epoch || sequence < inner.notices.sequence {
            return false;
        }
        if sequence == inner.notices.sequence {
            return inner.notices.page_exit == accepted;
        }
        inner.notices.sequence = sequence;
        inner.notices.page_exit = accepted;
        // A release can arrive before the timed-out acceptance. Invalidate
        // pending publications even if native delivery never observed the pause.
        inner.notices.generation += 1;
        true
    }

    pub(crate) fn set_native_exit(&self, accepted: bool) {
        let mut inner = self.inner.lock().unwrap();
        inner.notices.native_exit = accepted;
        if accepted {
            inner.notices.generation += 1;
        }
    }

    pub(crate) fn page_notice_ticket(&self, epoch: u32, sequence: u32) -> Option<u64> {
        let inner = self.inner.lock().unwrap();
        (inner.epoch == epoch && inner.notices.sequence == sequence && inner.notices.allowed())
            .then_some(inner.notices.generation)
    }

    pub(crate) fn notice_ticket(&self) -> Option<u64> {
        let inner = self.inner.lock().unwrap();
        // A queued native publication must still belong to the current period
        // of delivery when it reaches Windows, even if a failed exit has reset the gate.
        inner.notices.allowed().then_some(inner.notices.generation)
    }

    pub(crate) fn can_publish_notice(&self, ticket: u64) -> bool {
        self.notice_ticket() == Some(ticket)
    }

    pub(super) fn detach(&self) {
        self.inner.lock().unwrap().epoch += 1;
        self.changed.notify_all();
    }

    pub(super) fn add(&self, key: Key) {
        self.inner.lock().unwrap().lanes.insert(
            key.id,
            Lane {
                generation: key.generation,
                ..Default::default()
            },
        );
    }

    pub(super) fn discard(&self, key: Key) {
        let mut inner = self.inner.lock().unwrap();
        if inner.lane(key).is_some() {
            inner.lanes.remove(&key.id);
            self.changed.notify_all();
        }
    }

    pub(super) fn event(&self, key: Key, event: Event) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let Some(lane) = inner.lane(key) else {
            return false;
        };
        lane.queue.push_back(Frame::Event(event));
        self.changed.notify_all();
        true
    }

    pub(super) fn publish(&self, key: Key, data: &[u8], events: Vec<(usize, Event)>) {
        let mut inner = self.inner.lock().unwrap();
        let Some(l) = inner.lane(key) else { return };
        let wake = l.queue.is_empty();
        let mut start = 0;
        for (offset, event) in events {
            l.output(&data[start..offset]);
            l.queue.push_back(Frame::Event(event));
            start = offset;
        }
        l.output(&data[start..]);
        l.pressure();
        PROFILER.record(Stage::Queue, l.queued + l.sent - l.ack);
        let paused = if l.paused { PROFILER.mark() } else { None };
        if wake {
            self.changed.notify_all();
        }
        while inner.lane(key).is_some_and(|l| l.paused) {
            inner = self.changed.wait(inner).unwrap();
        }
        PROFILER.finish(paused, Stage::Pressure, 1);
    }

    pub(super) fn exit(&self, key: Key, state: Option<Details>, code: u32) {
        if let Some(l) = self.inner.lock().unwrap().lane(key) {
            if let Some(state) = state {
                l.queue.push_back(Frame::Event(Event::State(state)));
            }
            l.queue.push_back(Frame::Exit(code));
            self.changed.notify_all();
        }
    }

    pub fn ack(&self, epoch: u32, totals: &[Total]) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        inner.check(epoch)?;
        inner.ack(totals);
        self.changed.notify_all();
        Ok(())
    }

    pub fn poll(&self, epoch: u32, last: u32, totals: &[Total]) -> Result<Vec<u8>, String> {
        self.poll_text(epoch, last, totals)
            .map_err(|error| error.get().into())
    }

    pub(crate) fn poll_text(
        &self,
        epoch: u32,
        last: u32,
        totals: &[Total],
    ) -> Result<Vec<u8>, Text> {
        let mut inner = self.inner.lock().unwrap();
        inner.check_epoch(epoch)?;
        inner.ack(totals);
        self.changed.notify_all();
        let deadline = Instant::now() + IDLE;
        loop {
            inner.check_epoch(epoch)?;
            // A retry may already have been waiting when another poll took the batch.
            if last != inner.last {
                return if last.wrapping_add(1) == inner.last && !inner.kept.is_empty() {
                    Ok(inner.kept.clone())
                } else {
                    Err(Text::OutputSequenceMismatch)
                };
            }
            let now = Instant::now();
            let until = inner.answer_at(now, deadline);
            if now >= until {
                let batch = inner.batch();
                self.changed.notify_all();
                return Ok(batch);
            }
            inner = self.changed.wait_timeout(inner, until - now).unwrap().0;
        }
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
    "/tests/fixtures/unit-transport.json"
)));

#[cfg(test)]
mod tests {
    use super::*;
    use crate::language::{Locale, LocalizedText};
    use crate::status::State;
    use std::{sync::Arc, thread};

    fn key(id: u32) -> Key {
        Key { id, generation: 7 }
    }
    fn frames(batch: &[u8]) -> Vec<(u32, u8, &[u8])> {
        assert!(batch.len() <= BATCH);
        let mut input = &batch[4..];
        let mut frames = vec![];
        while !input.is_empty() {
            let read = |i| u32::from_le_bytes(input[i..i + 4].try_into().unwrap());
            assert_eq!(read(4), 7);
            let n = read(9) as usize;
            frames.push((read(0), input[8], &input[HEADER..HEADER + n]));
            input = &input[HEADER + n..];
        }
        frames
    }

    #[test]
    fn poll_failures_provide_each_translation() {
        let transport = Transport::default();
        let (epoch, _) = transport.attach();
        for (epoch, last, expected) in [
            (epoch.wrapping_add(1), 0, Text::PageOutdated),
            (epoch, 2, Text::OutputSequenceMismatch),
        ] {
            let error = LocalizedText::from(transport.poll_text(epoch, last, &[]).unwrap_err());
            for locale in [Locale::En, Locale::Ja] {
                assert_eq!(error.in_locale(locale), expected.in_locale(locale));
            }
        }
    }

    #[test]
    fn a_notice_for_the_matching_generation_survives_reattachment() {
        let t = Transport::default();
        t.attach();
        t.add(key(1));
        let notice =
            Event::Notice(crate::message::Message::new("", STRINGS.get("notice_text")).unwrap());
        assert!(!t.event(key(2), notice.clone()));
        assert!(!t.event(
            Key {
                id: 1,
                generation: 8
            },
            notice.clone()
        ));
        assert!(t.event(key(1), notice));
        let (epoch, _) = t.attach();
        let batch = t.poll(epoch, 0, &[]).unwrap();
        assert_eq!(
            frames(&batch),
            [(1, EVENT, STRINGS.get("notice_frame").as_bytes())]
        );
        let (_, screens) = t.attach();
        assert_eq!(screens[&1].status, Details::default());
    }

    #[test]
    fn collection_window_starts_at_the_previous_answer() {
        let mut inner = Inner::default();
        let now = Instant::now();
        let idle = now + IDLE;
        assert_eq!(inner.answer_at(now, idle), idle);
        inner.lanes.entry(1).or_default().output(b"x");
        assert_eq!(inner.answer_at(now, idle), now);
        inner.last_answer = Some(now);
        assert_eq!(inner.answer_at(now + COLLECT / 2, idle), now + COLLECT);
        assert!(inner.answer_at(now + COLLECT * 2, idle) <= now + COLLECT * 2);
    }

    #[test]
    fn attachment_restores_only_the_modes_and_details_already_delivered() {
        let t = Transport::default();
        let (epoch, _) = t.attach();
        t.add(key(1));
        t.add(key(2));
        let bytes = b"\x1b[?2004h";
        let details = Details {
            state: State::Blocked,
            kind: Some("auth".into()),
            msg: Some(STRINGS.get("authentication_message").into()),
        };
        t.publish(key(1), bytes, vec![(bytes.len(), Event::State(details))]);
        t.poll(epoch, 0, &[]).unwrap();
        t.publish(
            key(1),
            b"\x1bc",
            vec![(2, Event::State(Details::default()))],
        );
        let (next, screens) = t.attach();
        assert_eq!(
            serde_json::to_value(&screens[&1]).unwrap(),
            serde_json::json!({
                "modes":"\x1b[?2004h", "exited":false, "state":"blocked", "kind":"auth", "msg":STRINGS.get("authentication_message")
            })
        );
        assert_eq!(screens[&2].modes, "");
        assert_eq!(frames(&t.poll(next, 0, &[]).unwrap())[0].2, b"\x1bc");
        let (_, screens) = t.attach();
        assert_eq!(screens[&1].modes, "");
        assert_eq!(screens[&1].status, Details::default());
    }

    #[test]
    fn simultaneous_retries_receive_the_same_batch() {
        let t = Transport::default();
        let (epoch, _) = t.attach();
        for id in 1..=2 {
            t.add(key(id));
            t.publish(key(id), b"x", vec![]);
        }
        t.poll(epoch, 0, &[]).unwrap();
        thread::scope(|scope| {
            let poll = |id| {
                t.poll(
                    epoch,
                    1,
                    &[Total {
                        key: key(id),
                        bytes: 1,
                    }],
                )
                .unwrap()
            };
            let first = scope.spawn(move || poll(1));
            let retry = scope.spawn(move || poll(2));
            // Each poll acknowledges a different byte before releasing the lock to wait.
            let (guard, timeout) = t
                .changed
                .wait_timeout_while(t.inner.lock().unwrap(), Duration::from_secs(2), |inner| {
                    inner.lanes.values().any(|l| l.ack == 0)
                })
                .unwrap();
            drop(guard);
            assert!(!timeout.timed_out());
            t.publish(key(1), &vec![42; BATCH], vec![]);
            let batch = first.join().unwrap();
            assert_eq!(batch, retry.join().unwrap());
            let tail = t.poll(epoch, 2, &[]).unwrap();
            assert_eq!(
                [frames(&batch)[0].2, frames(&tail)[0].2].concat(),
                vec![42; BATCH]
            );
        });
    }

    #[test]
    fn concurrent_producers_replay_and_resume_byte_for_byte() {
        let t = Arc::new(Transport::default());
        let (e, _) = t.attach();
        let mut producers = vec![];
        let mut expected = vec![];
        for id in 0..3 {
            let t = t.clone();
            t.add(key(id));
            let bytes: Vec<_> = (0..PAUSE + 1).map(|n| (n + id as u64) as u8).collect();
            expected.push(bytes.clone());
            producers.push(thread::spawn(move || {
                t.publish(key(id), &bytes, vec![]);
                t.exit(key(id), Some(State::Done.into()), 37);
            }));
        }
        let mut received = [vec![], vec![], vec![]];
        let mut last = 0;
        let mut exits = 0;
        let mut totals = vec![];
        while exits < 3 {
            let batch = t.poll(e, last, &totals).unwrap();
            assert_eq!(batch, t.poll(e, last, &totals).unwrap());
            last += 1;
            for (id, kind, data) in frames(&batch) {
                let i = id as usize;
                match kind {
                    OUTPUT => received[i].extend_from_slice(data),
                    EXIT => {
                        assert_eq!(data, 37u32.to_le_bytes());
                        assert_eq!(expected[i], received[i]);
                        exits += 1;
                    }
                    EVENT => assert_eq!(data, br#"{"state":"done"}"#),
                    _ => panic!(),
                }
            }
            totals = received
                .iter()
                .enumerate()
                .map(|(i, b)| Total {
                    key: key(i as u32),
                    bytes: b.len() as u64,
                })
                .collect();
            if last > 3 {
                t.ack(e, &totals).unwrap();
                t.ack(e, &totals).unwrap();
                t.ack(
                    e,
                    &[Total {
                        key: key(0),
                        bytes: 1,
                    }],
                )
                .unwrap();
            }
        }
        for p in producers {
            p.join().unwrap();
        }
    }

    #[test]
    fn an_echo_and_twelve_busy_tabs_all_make_progress_in_the_first_batch() {
        const ECHO_TAB: u32 = 13;
        let t = Transport::default();
        let (epoch, _) = t.attach();
        let flood = vec![b'x'; 512 * 1024];
        let echo = b"echo\n";
        for id in 1..=ECHO_TAB {
            t.add(key(id));
            let data: &[u8] = if id == ECHO_TAB { echo } else { &flood };
            t.publish(key(id), data, vec![]);
        }

        let batch = t.poll(epoch, 0, &[]).unwrap();
        let output = frames(&batch);
        assert!(output.contains(&(ECHO_TAB, OUTPUT, &echo[..])));
        for id in 1..=ECHO_TAB {
            assert!(
                output
                    .iter()
                    .any(|&(tab, kind, bytes)| tab == id && kind == OUTPUT && !bytes.is_empty()),
                "tab {id}"
            );
        }
    }

    #[test]
    fn exit_publication_resumes_only_for_the_current_page_and_sequence() {
        let t = Transport::default();
        let (epoch, _) = t.attach();
        let original_ticket = t.notice_ticket().unwrap();
        assert!(t.page_notice_ticket(epoch, 0).is_some());

        t.set_page_exit(epoch, 1, true);
        assert!(t.page_notice_ticket(epoch, 0).is_none());
        assert!(t.notice_ticket().is_none());

        t.set_page_exit(epoch, 2, false);
        let resumed_ticket = t.page_notice_ticket(epoch, 2).unwrap();
        t.set_page_exit(epoch, 2, false);
        t.set_page_exit(epoch, 1, true);
        assert_eq!(t.page_notice_ticket(epoch, 2), Some(resumed_ticket));
        assert!(t.page_notice_ticket(epoch, 0).is_none());
        assert!(!t.can_publish_notice(original_ticket));
        assert!(t.can_publish_notice(t.notice_ticket().unwrap()));

        t.set_page_exit(epoch, 3, true);
        let (next_epoch, _) = t.attach();
        t.set_page_exit(epoch, 4, true);
        assert!(t.page_notice_ticket(next_epoch, 0).is_some());
        assert!(t.page_notice_ticket(epoch, 3).is_none());

        t.set_page_exit(next_epoch, 1, true);
        t.set_page_exit(epoch, 5, false);
        assert!(t.page_notice_ticket(next_epoch, 1).is_none());
        assert!(t.notice_ticket().is_none());
        t.set_page_exit(next_epoch, 0, false);
        assert!(t.notice_ticket().is_none());
    }

    #[test]
    fn native_exit_suppression_survives_page_changes_and_resumes_after_a_failed_destroy() {
        let t = Transport::default();
        let (epoch, _) = t.attach();
        let original_ticket = t.notice_ticket().unwrap();
        t.set_native_exit(true);
        t.set_page_exit(epoch, 1, false);
        let (next_epoch, _) = t.attach();
        assert!(t.page_notice_ticket(next_epoch, 0).is_none());
        assert!(t.notice_ticket().is_none());

        t.set_native_exit(false);
        assert!(t.page_notice_ticket(next_epoch, 0).is_some());
        assert!(!t.can_publish_notice(original_ticket));
    }

    #[test]
    fn release_before_late_acceptance_invalidates_pending_native_publications() {
        let t = Transport::default();
        let (epoch, _) = t.attach();
        let original_ticket = t.notice_ticket().unwrap();
        assert!(t.set_page_exit(epoch, 2, false));
        assert!(!t.can_publish_notice(original_ticket));
        let released = t.page_notice_ticket(epoch, 2).unwrap();
        assert!(t.set_page_exit(epoch, 2, false));
        assert!(!t.set_page_exit(epoch, 2, true));
        assert!(!t.set_page_exit(epoch, 1, true));
        assert_eq!(t.page_notice_ticket(epoch, 2), Some(released));
        assert!(t.set_page_exit(epoch, 3, true));
        assert!(!t.set_page_exit(epoch, 2, false));
        assert!(t.page_notice_ticket(epoch, 3).is_none());
        let (next, _) = t.attach();
        assert!(!t.set_page_exit(epoch, 2, false));
        assert!(t.page_notice_ticket(next, 0).is_some());
    }

    #[test]
    fn pause_hysteresis_stale_generation_and_epoch_change() {
        let t = Arc::new(Transport::default());
        let (e, _) = t.attach();
        let k = key(1);
        t.add(k);
        let producer = t.clone();
        let join =
            thread::spawn(move || producer.publish(k, &vec![42; PAUSE as usize + 1], vec![]));
        let b = t.poll(e, 0, &[]).unwrap();
        let sent = frames(&b)[0].2.len();
        let paused = || t.inner.lock().unwrap().lanes[&1].paused;
        assert!(paused());
        let b = t.poll(e, 1, &[]).unwrap();
        let sent = sent + frames(&b)[0].2.len();
        t.ack(
            e,
            &[Total {
                key: Key {
                    id: 1,
                    generation: 8,
                },
                bytes: sent as u64,
            }],
        )
        .unwrap();
        t.ack(
            e,
            &[Total {
                key: k,
                bytes: PAUSE + 1 - RESUME,
            }],
        )
        .unwrap();
        assert!(paused());
        let (next, _) = t.attach();
        join.join().unwrap();
        assert!(!paused());
        assert!(t.ack(e, &[]).is_err());
        assert!(t.poll(e, 2, &[]).is_err());
        assert_eq!(
            frames(&t.poll(next, 0, &[]).unwrap())[0].2.len(),
            PAUSE as usize + 1 - sent
        );
        t.discard(key(1));
        t.publish(k, b"gone", vec![]);
        assert!(t.inner.lock().unwrap().lanes.is_empty());
    }
}
