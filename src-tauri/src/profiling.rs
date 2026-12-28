//! Numeric, process-local samples. Producers never wait for a snapshot or a file.
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    io::{self, BufWriter, Write},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::Instant,
};

const CAPACITY: usize = 32_768;
const PAGE_CAPACITY: usize = 16_384;

#[repr(u32)]
#[derive(Clone, Copy)]
pub enum Stage {
    Queue = 1,
    Dispatch = 2,
    Ack = 3,
    Pressure = 4,
    Accepted = 5,
    Signal = 6,
    Read = 7,
    Receipt = 8,
    Windows = 9,
}

// Elapsed milliseconds, stage, count or volume, elapsed microseconds.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Sample(u32, u32, u32, u32);

#[derive(Clone, Copy)]
pub struct Mark(u32, Instant);

struct Recording {
    session: u32,
    start: Instant,
    rows: VecDeque<Sample>,
    overwritten: u64,
}

pub struct Profiler {
    // Keep the session (high half) and missed samples (low half) together.
    // A writer that lost the lock must never charge a later recording.
    counters: AtomicU64,
    data: Mutex<Option<Recording>>,
}

pub static PROFILER: Profiler = Profiler::new();

impl Profiler {
    const fn new() -> Self {
        Self {
            counters: AtomicU64::new(0),
            data: Mutex::new(None),
        }
    }

    pub fn start(&self, enabled: bool) -> u32 {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let mut data = self.data.lock().unwrap();
        self.counters.store(0, Ordering::Release);
        *data = None;
        if !enabled {
            return 0;
        }
        let session = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                Some(n.wrapping_add(1).max(1))
            })
            .unwrap();
        *data = Some(Recording {
            session,
            start: Instant::now(),
            rows: VecDeque::with_capacity(CAPACITY),
            overwritten: 0,
        });
        self.counters
            .store(u64::from(session) << 32, Ordering::Release);
        session
    }

    fn active(&self) -> u32 {
        (self.counters.load(Ordering::Acquire) >> 32) as u32
    }

    pub fn mark(&self) -> Option<Mark> {
        let session = self.active();
        (session != 0).then(|| Mark(session, Instant::now()))
    }

    pub fn record(&self, stage: Stage, value: u64) {
        if let Some(start) = self.mark() {
            self.add(stage, value, start, 0);
        }
    }

    pub fn finish(&self, start: Option<Mark>, stage: Stage, value: u64) {
        if let Some(Mark(session, at)) = start {
            let now = Instant::now();
            let us = now.duration_since(at).as_micros().min(u32::MAX as u128) as u32;
            self.add(stage, value, Mark(session, now), us);
        }
    }

    fn add(&self, stage: Stage, value: u64, Mark(session, now): Mark, us: u32) {
        let Ok(mut data) = self.data.try_lock() else {
            let _ = self
                .counters
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                    (v >> 32 == u64::from(session) && v as u32 != u32::MAX).then(|| v + 1)
                });
            return;
        };
        let Some(data) = data.as_mut().filter(|d| d.session == session) else {
            return;
        };
        let ms = now
            .saturating_duration_since(data.start)
            .as_millis()
            .min(u32::MAX as u128);
        if data.rows.len() == CAPACITY {
            data.rows.pop_front();
            data.overwritten += 1;
        }
        data.rows.push_back(Sample(
            ms as u32,
            stage as u32,
            value.min(u32::MAX as u64) as u32,
            us,
        ));
    }

    pub fn current(&self, session: u32) -> bool {
        session != 0 && session == self.active()
    }

    pub fn snapshot(&self, session: u32, page: Page) -> Option<Snapshot> {
        if !page.valid() {
            return None;
        }
        let data = self.data.lock().ok()?;
        let data = data.as_ref().filter(|d| d.session == session)?;
        Some(Snapshot {
            version: 1,
            native: data.rows.iter().copied().collect(),
            lost: data.overwritten + u64::from(self.counters.load(Ordering::Relaxed) as u32),
            page,
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    rows: Vec<Sample>,
    lost: u32,
}

impl Page {
    fn valid(&self) -> bool {
        self.rows.len() <= PAGE_CAPACITY
            && self.rows.iter().all(|s| matches!(s.1, 11..=15))
            && self.rows.windows(2).all(|pair| pair[0].0 <= pair[1].0)
    }
}

#[derive(Serialize)]
pub struct Snapshot {
    version: u8,
    native: Vec<Sample>,
    lost: u64,
    page: Page,
}

impl Snapshot {
    pub fn write(&self, path: &Path) -> io::Result<()> {
        let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        {
            let mut writer = BufWriter::new(file.as_file_mut());
            serde_json::to_writer(&mut writer, self)?;
            writer.flush()?;
        }
        file.as_file().sync_all()?;
        file.persist_noclobber(path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn empty() -> Page {
        Page {
            rows: vec![],
            lost: 0,
        }
    }

    #[test]
    fn a_blocked_old_writer_cannot_increase_losses_after_restart() {
        let p = Profiler::new();
        p.start(true);
        let old = p.mark();
        p.start(false);
        let next = p.start(true);
        let held = p.data.lock().unwrap();
        p.finish(old, Stage::Receipt, 1);
        p.record(Stage::Queue, 1);
        drop(held);
        let snapshot = p.snapshot(next, empty()).unwrap();
        assert!(snapshot.native.is_empty());
        assert_eq!(snapshot.lost, 1);
    }

    #[test]
    fn wrap_drop_and_disable_are_independent_of_producers() {
        assert_eq!(size_of::<Sample>(), 16);
        let p = Profiler::new();
        p.record(Stage::Queue, 1);
        assert!(p.mark().is_none());
        assert!(p.snapshot(0, empty()).is_none());
        let session = p.start(true);
        let old = p.mark();
        for n in 0..(CAPACITY + 11) {
            p.record(Stage::Dispatch, n as u64);
        }
        let held = p.data.lock().unwrap();
        p.record(Stage::Queue, 3);
        drop(held);
        let snapshot = p.snapshot(session, empty()).unwrap();
        assert_eq!(snapshot.native.len(), CAPACITY);
        assert_eq!(snapshot.lost, 12);
        assert_eq!(snapshot.native[0].2, 11);
        assert_eq!(snapshot.native.last().unwrap().2, CAPACITY as u32 + 10);
        p.start(false);
        assert!(p.data.lock().unwrap().is_none());
        assert!(p.snapshot(session, empty()).is_none());
        let next = p.start(true);
        p.finish(old, Stage::Receipt, 1);
        assert!(p.snapshot(next, empty()).unwrap().native.is_empty());
    }

    #[test]
    fn only_numeric_samples_survive_and_existing_data_is_preserved() {
        let p = Profiler::new();
        let session = p.start(true);
        p.record(Stage::Accepted, 1);
        let page = |rows| Page { rows, lost: 4 };
        for invalid in [
            vec![Sample(1, 9, 0, 0)],
            vec![Sample(1, 16, 0, 0)],
            vec![Sample(1, 11, 0, 0); PAGE_CAPACITY + 1],
            vec![Sample(2, 11, 0, 0), Sample(1, 11, 0, 0)],
        ] {
            assert!(p.snapshot(session, page(invalid)).is_none());
        }
        for bad in [
            json!({"rows":[],"lost":0,"body":"x"}),
            json!({"rows":[[1,11,"x",0]],"lost":0}),
        ] {
            assert!(serde_json::from_value::<Page>(bad).is_err());
        }
        let s = p
            .snapshot(session, page(vec![Sample(1, 11, 2, 3)]))
            .unwrap();
        let dir = tempfile::tempdir_in("target").unwrap();
        let path = dir.path().join("sample.json");
        std::fs::write(&path, b"x").unwrap();
        assert!(s.write(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"x");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        let path = dir.path().join("other.json");
        s.write(&path).unwrap();
        let v: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            v,
            json!({"version":1,"lost":0,"native":[[v["native"][0][0],5,1,0]],"page":{"rows":[[1,11,2,3]],"lost":4}})
        );
    }
}
